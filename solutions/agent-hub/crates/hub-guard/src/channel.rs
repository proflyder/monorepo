use std::sync::Arc;

use hub_identity::signer::Signer;
use hub_protocol::contract::EXPORTER_BYTES;
use hub_protocol::key::PublicKey;
use hub_transport::ByteStream;
use hub_transport::tls::{AnyKey, IdentityError, TlsIdentity};

pub struct Secured<S> {
    pub stream: S,
    pub peer: PublicKey,
    pub exporter: [u8; EXPORTER_BYTES],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the client did not complete the channel handshake")]
pub struct HandshakeFailed;

pub trait ChannelAcceptor<S: ByteStream>: Send + Sync + 'static {
    type Stream: ByteStream;

    fn accept(
        &self,
        raw: S,
    ) -> impl Future<Output = Result<Secured<Self::Stream>, HandshakeFailed>> + Send;
}

pub struct PinnedAcceptor(hub_transport::channel::ChannelAcceptor);

impl PinnedAcceptor {
    pub fn new<S: Signer>(node_key: Arc<S>) -> Result<Self, IdentityError> {
        let identity = TlsIdentity::new(node_key)?;
        hub_transport::channel::ChannelAcceptor::new(&identity, Arc::new(AnyKey)).map(Self)
    }
}

impl<S: ByteStream> ChannelAcceptor<S> for PinnedAcceptor {
    type Stream = hub_transport::tls::Secured<S>;

    async fn accept(&self, raw: S) -> Result<Secured<Self::Stream>, HandshakeFailed> {
        let stream = self.0.accept(raw).await.map_err(|_| HandshakeFailed)?;
        Ok(Secured {
            peer: stream.peer_key().clone(),
            exporter: *stream.exporter(),
            stream,
        })
    }
}
