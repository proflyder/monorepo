mod identity;
mod peer;

pub use identity::{IdentityError, TlsIdentity};
pub use peer::{AnyKey, PeerCheck, PinnedKey};

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use hub_protocol::contract::{
    CHANNEL_ALPN, CHANNEL_EXPORTER_LABEL, EXPORTER_BYTES, TUNNEL_ALPN, TUNNEL_EXPORTER_LABEL,
};
use hub_protocol::key::{NodeId, PublicKey};
use rustls::client::Resumption;
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::ServerName;
use rustls::server::NoServerSessionStorage;
use rustls::sign::SingleCertAndKey;
use rustls::version::TLS13;
use rustls::{AlertDescription, CertificateError, ClientConfig, ServerConfig};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

use crate::ByteStream;
use peer::KeyVerifier;

const UNSENT_NAME: &str = "hub.internal";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    alpn: &'static str,
    exporter_label: &'static str,
}

pub const TUNNEL: Profile = Profile {
    alpn: TUNNEL_ALPN,
    exporter_label: TUNNEL_EXPORTER_LABEL,
};

pub const CHANNEL: Profile = Profile {
    alpn: CHANNEL_ALPN,
    exporter_label: CHANNEL_EXPORTER_LABEL,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TlsError {
    #[error("the peer does not hold the expected key")]
    PeerRefused,
    #[error("the relay does not know the name")]
    UnknownName,
    #[error("the connection ended during the handshake")]
    Closed,
    #[error("the peer broke the handshake")]
    Handshake,
}

impl From<io::Error> for TlsError {
    fn from(error: io::Error) -> Self {
        let Some(tls) = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        else {
            return Self::Closed;
        };
        match tls {
            rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure) => {
                Self::PeerRefused
            }
            rustls::Error::AlertReceived(AlertDescription::UnrecognisedName) => Self::UnknownName,
            _ => Self::Handshake,
        }
    }
}

#[derive(Debug)]
pub struct Secured<S> {
    stream: TlsStream<S>,
    peer_key: PublicKey,
    exporter: [u8; EXPORTER_BYTES],
}

impl<S: ByteStream> Secured<S> {
    fn new(stream: TlsStream<S>, profile: Profile) -> Result<Self, TlsError> {
        let (_, connection) = stream.get_ref();
        if connection.alpn_protocol() != Some(profile.alpn.as_bytes()) {
            return Err(TlsError::Handshake);
        }
        let peer_key = connection
            .peer_certificates()
            .and_then(<[_]>::first)
            .and_then(peer::certificate_key)
            .ok_or(TlsError::PeerRefused)?;
        let exporter = match &stream {
            TlsStream::Client(client) => client.get_ref().1.export_keying_material(
                [0; EXPORTER_BYTES],
                profile.exporter_label.as_bytes(),
                None,
            ),
            TlsStream::Server(server) => server.get_ref().1.export_keying_material(
                [0; EXPORTER_BYTES],
                profile.exporter_label.as_bytes(),
                None,
            ),
        }
        .map_err(|_| TlsError::Handshake)?;
        Ok(Self {
            stream,
            peer_key,
            exporter,
        })
    }

    #[must_use]
    pub const fn peer_key(&self) -> &PublicKey {
        &self.peer_key
    }

    #[must_use]
    pub const fn exporter(&self) -> &[u8; EXPORTER_BYTES] {
        &self.exporter
    }
}

impl<S: ByteStream> AsyncRead for Secured<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl<S: ByteStream> AsyncWrite for Secured<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

#[derive(Clone)]
pub struct TlsClient {
    connector: TlsConnector,
    profile: Profile,
}

impl TlsClient {
    pub fn new(
        profile: Profile,
        identity: &TlsIdentity,
        peer: Arc<dyn PeerCheck>,
    ) -> Result<Self, IdentityError> {
        let provider = provider();
        let verifier = Arc::new(KeyVerifier::new(peer, &provider));
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| IdentityError)?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_client_cert_resolver(Arc::new(SingleCertAndKey::from(identity.certified())));
        config.alpn_protocols = vec![profile.alpn.into()];
        config.resumption = Resumption::disabled();
        config.enable_early_data = false;
        config.enable_sni = profile == CHANNEL;
        Ok(Self {
            connector: Arc::new(config).into(),
            profile,
        })
    }

    pub async fn connect<S: ByteStream>(&self, stream: S) -> Result<Secured<S>, TlsError> {
        self.connect_as(UNSENT_NAME.to_owned(), stream).await
    }

    pub async fn connect_to<S: ByteStream>(
        &self,
        node: &NodeId,
        stream: S,
    ) -> Result<Secured<S>, TlsError> {
        self.connect_as(node.server_name(), stream).await
    }

    async fn connect_as<S: ByteStream>(
        &self,
        name: String,
        stream: S,
    ) -> Result<Secured<S>, TlsError> {
        let name = ServerName::try_from(name).map_err(|_| TlsError::Handshake)?;
        let stream = self.connector.connect(name, stream).await?;
        Secured::new(stream.into(), self.profile)
    }
}

#[derive(Clone)]
pub struct TlsServer {
    acceptor: TlsAcceptor,
    profile: Profile,
}

impl TlsServer {
    pub fn new(
        profile: Profile,
        identity: &TlsIdentity,
        peer: Arc<dyn PeerCheck>,
    ) -> Result<Self, IdentityError> {
        let provider = provider();
        let verifier = Arc::new(KeyVerifier::new(peer, &provider));
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&TLS13])
            .map_err(|_| IdentityError)?
            .with_client_cert_verifier(verifier)
            .with_cert_resolver(Arc::new(SingleCertAndKey::from(identity.certified())));
        config.alpn_protocols = vec![profile.alpn.into()];
        config.session_storage = Arc::new(NoServerSessionStorage {});
        config.send_tls13_tickets = 0;
        config.max_early_data_size = 0;
        Ok(Self {
            acceptor: Arc::new(config).into(),
            profile,
        })
    }

    pub async fn accept<S: ByteStream>(&self, stream: S) -> Result<Secured<S>, TlsError> {
        let stream = self.acceptor.accept(stream).await?;
        Secured::new(stream.into(), self.profile)
    }
}

fn provider() -> Arc<CryptoProvider> {
    use aws_lc_rs::{cipher_suite, kx_group};

    Arc::new(CryptoProvider {
        cipher_suites: vec![
            cipher_suite::TLS13_AES_128_GCM_SHA256,
            cipher_suite::TLS13_AES_256_GCM_SHA384,
            cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
        ],
        kx_groups: vec![
            kx_group::X25519MLKEM768,
            kx_group::X25519,
            kx_group::SECP256R1,
        ],
        ..aws_lc_rs::default_provider()
    })
}
