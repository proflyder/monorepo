use std::sync::Arc;
use std::time::Duration;

use hub_protocol::key::{KeyDigest, NodeId};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::backoff::Backoff;
use crate::tls::{
    CHANNEL, IdentityError, PeerCheck, PinnedKey, Secured, TlsClient, TlsError, TlsIdentity,
    TlsServer,
};
use crate::{ByteStream, RelayDialer, TransportError};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChannelError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("the node does not hold the enrolled key")]
    WrongNode,
    #[error("the handshake with the node failed")]
    Handshake,
}

impl ChannelError {
    const fn is_temporary(self) -> bool {
        matches!(
            self,
            Self::Transport(TransportError::Unreachable | TransportError::NodeOffline)
        )
    }
}

impl From<TlsError> for ChannelError {
    fn from(error: TlsError) -> Self {
        match error {
            TlsError::PeerRefused => Self::WrongNode,
            TlsError::UnknownName | TlsError::Closed => {
                Self::Transport(TransportError::NodeOffline)
            }
            TlsError::Handshake => Self::Handshake,
        }
    }
}

pub struct ChannelConnector<D> {
    dialer: D,
    tls: TlsClient,
    node: NodeId,
    hold: Duration,
}

impl<D: RelayDialer> ChannelConnector<D> {
    pub fn new(
        dialer: D,
        identity: &TlsIdentity,
        node_key: KeyDigest,
        hold: Duration,
    ) -> Result<Self, IdentityError> {
        Ok(Self {
            dialer,
            tls: TlsClient::new(CHANNEL, identity, Arc::new(PinnedKey(node_key)))?,
            node: node_key.into(),
            hold,
        })
    }

    pub async fn connect(&self) -> Result<Secured<D::Stream>, ChannelError> {
        let deadline = Instant::now() + self.hold;
        let mut backoff = Backoff::default();
        let mut last = ChannelError::Transport(TransportError::Unreachable);
        loop {
            match timeout_at(deadline, self.attempt()).await {
                Ok(Err(error)) if error.is_temporary() => last = error,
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

    async fn attempt(&self) -> Result<Secured<D::Stream>, ChannelError> {
        let stream = self.dialer.dial(&self.node).await?;
        timeout(HANDSHAKE_TIMEOUT, self.tls.connect_to(&self.node, stream))
            .await
            .map_err(|_| TransportError::NodeOffline)?
            .map_err(Into::into)
    }
}

#[derive(Clone)]
pub struct ChannelAcceptor {
    tls: TlsServer,
}

impl ChannelAcceptor {
    pub fn new(identity: &TlsIdentity, clients: Arc<dyn PeerCheck>) -> Result<Self, IdentityError> {
        Ok(Self {
            tls: TlsServer::new(CHANNEL, identity, clients)?,
        })
    }

    pub async fn accept<S: ByteStream>(&self, stream: S) -> Result<Secured<S>, TlsError> {
        timeout(HANDSHAKE_TIMEOUT, self.tls.accept(stream))
            .await
            .map_err(|_| TlsError::Closed)?
    }
}
