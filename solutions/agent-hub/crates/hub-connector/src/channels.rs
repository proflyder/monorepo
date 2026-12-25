use std::sync::Arc;
use std::time::Duration;

use hub_identity::signer::Signer;
use hub_protocol::key::{AppId, ClientId, KeyDigest, NodeId, PublicKey};
use hub_transport::backoff::Backoff;
use hub_transport::channel::{ChannelConnector, ChannelError};
use hub_transport::dialer::TcpRelayDialer;
use hub_transport::tls::{IdentityError, TlsIdentity};
use hub_transport::{RelayDialer, TransportError};
use tokio::time::{Instant, sleep, timeout_at};

use crate::session::{AppStream, CallError, Session};

const DIAL_LIMIT: Duration = Duration::from_secs(3);
const REPORT_MARGIN: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Endpoint {
    pub node_key: KeyDigest,
    pub relay_address: String,
}

impl Endpoint {
    #[must_use]
    pub fn node(&self) -> NodeId {
        self.node_key.into()
    }
}

pub trait RelayDialers: Send + Sync + 'static {
    type Dialer: RelayDialer;

    fn dialer(&self, relay_address: &str) -> Self::Dialer;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TcpDialers;

impl RelayDialers for TcpDialers {
    type Dialer = TcpRelayDialer;

    fn dialer(&self, relay_address: &str) -> TcpRelayDialer {
        TcpRelayDialer::new(relay_address.to_owned(), DIAL_LIMIT)
    }
}

pub type StreamOf<D> = <<D as RelayDialers>::Dialer as RelayDialer>::Stream;

fn clearer(last: CallError, next: CallError) -> CallError {
    if next == CallError::Channel(TransportError::Unreachable.into()) {
        last
    } else {
        next
    }
}

pub struct Channels<D> {
    dialers: D,
    identity: TlsIdentity,
    key: PublicKey,
    hold: Duration,
}

impl<D: RelayDialers> Channels<D> {
    pub fn new<K: Signer>(dialers: D, key: K, hold: Duration) -> Result<Self, IdentityError> {
        let key = Arc::new(key);
        Ok(Self {
            dialers,
            identity: TlsIdentity::new(key.clone())?,
            key: key.public_key().clone(),
            hold,
        })
    }

    #[must_use]
    pub const fn key(&self) -> &PublicKey {
        &self.key
    }

    #[must_use]
    pub fn client(&self) -> ClientId {
        self.key.digest().into()
    }

    pub async fn session(&self, endpoint: &Endpoint) -> Result<Session<StreamOf<D>>, CallError> {
        self.connect(endpoint, self.hold).await
    }

    pub async fn open_app(
        &self,
        endpoint: &Endpoint,
        app: &AppId,
    ) -> Result<AppStream<StreamOf<D>>, CallError> {
        let deadline = Instant::now() + self.hold;
        let mut backoff = Backoff::default();
        let mut last = CallError::Channel(TransportError::Unreachable.into());
        loop {
            match timeout_at(deadline, self.attempt(endpoint, app, deadline)).await {
                Ok(Err(error)) if error.is_temporary() => last = clearer(last, error),
                Ok(result) => return result,
                Err(_) => return Err(last),
            }
            let delay = backoff.next_delay();
            if Instant::now() + delay >= deadline {
                return Err(last);
            }
            sleep(delay).await;
        }
    }

    async fn attempt(
        &self,
        endpoint: &Endpoint,
        app: &AppId,
        deadline: Instant,
    ) -> Result<AppStream<StreamOf<D>>, CallError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        self.connect(endpoint, remaining.saturating_sub(REPORT_MARGIN))
            .await?
            .open_app(app)
            .await
    }

    async fn connect(
        &self,
        endpoint: &Endpoint,
        hold: Duration,
    ) -> Result<Session<StreamOf<D>>, CallError> {
        let connector = ChannelConnector::new(
            self.dialers.dialer(&endpoint.relay_address),
            &self.identity,
            endpoint.node_key,
            hold,
        )
        .map_err(|_| ChannelError::Handshake)?;
        Ok(Session::new(connector.connect().await?))
    }
}
