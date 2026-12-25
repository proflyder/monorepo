mod outbox;
mod session;
mod supervisor;
mod wake;

use std::sync::Arc;
use std::time::Duration;

use hub_identity::signer::Signer;
use hub_protocol::common::Signal;
use hub_protocol::key::{KeyDigest, NodeId};
use hub_protocol::port::Clock;
use hub_protocol::tunnel::ErrorCode;
use tokio::sync::{Mutex, Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use crate::join_token::JoinToken;
use crate::link::LinkStream;
use crate::tls::{IdentityError, PinnedKey, TUNNEL, TlsClient, TlsIdentity};
use crate::{TransportError, Tunnel};
use outbox::Outbox;
use session::Handshake;
use supervisor::Supervisor;

pub const DEFAULT_MAX_STREAMS: u32 = 64;

#[derive(Clone, Debug)]
pub struct TunnelConfig {
    pub relay_address: String,
    pub relay_key: KeyDigest,
    pub join: Option<JoinToken>,
    pub max_streams: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelStatus {
    Connecting,
    Online,
    Refused(ErrorCode),
    Closed,
}

pub struct RelayTunnel {
    streams: Mutex<mpsc::Receiver<LinkStream>>,
    outbox: Outbox,
    status: watch::Receiver<TunnelStatus>,
    redial: Arc<Notify>,
    stop: CancellationToken,
    _supervisor: AbortOnDropHandle<()>,
}

impl RelayTunnel {
    pub fn start<N: Signer, T: Signer, C: Clock>(
        config: TunnelConfig,
        node_key: Arc<N>,
        tunnel_key: Arc<T>,
        clock: Arc<C>,
    ) -> Result<Self, IdentityError> {
        let tunnel_digest = tunnel_key.public_key().digest();
        let tls = TlsClient::new(
            TUNNEL,
            &TlsIdentity::new(tunnel_key)?,
            Arc::new(PinnedKey(config.relay_key)),
        )?;
        let streams_in_total = usize::try_from(config.max_streams).unwrap_or(usize::MAX);
        let (stream_sender, streams) = mpsc::channel(streams_in_total.clamp(1, 1024));
        let (outbox, signals) = outbox::channel();
        let (status_sender, status) = watch::channel(TunnelStatus::Connecting);
        let redial = Arc::new(Notify::new());
        let stop = CancellationToken::new();
        let handshake = Handshake {
            address: config.relay_address,
            tls,
            node: NodeId::from(node_key.public_key().digest()),
            node_key,
            tunnel_key: tunnel_digest,
            join: config.join,
            max_streams: config.max_streams,
        };
        let supervisor = Supervisor {
            handshake,
            streams: stream_sender,
            signals,
            status: status_sender,
            redial: redial.clone(),
            stop: stop.clone(),
            clock,
        };
        Ok(Self {
            streams: Mutex::new(streams),
            outbox,
            status,
            redial,
            stop,
            _supervisor: AbortOnDropHandle::new(tokio::spawn(supervisor.run())),
        })
    }

    #[must_use]
    pub fn status(&self) -> watch::Receiver<TunnelStatus> {
        self.status.clone()
    }

    pub fn network_changed(&self) {
        self.redial.notify_one();
    }

    pub async fn drain(&self, grace: Duration) {
        self.stop.cancel();
        let mut status = self.status.clone();
        let closed = status.wait_for(|status| *status == TunnelStatus::Closed);
        if tokio::time::timeout(grace, closed).await.is_err() {
            tracing::warn!("streams were still open when the tunnel closed");
        }
    }
}

impl Tunnel for RelayTunnel {
    type Stream = LinkStream;

    async fn accept(&self) -> Result<LinkStream, TransportError> {
        self.streams
            .lock()
            .await
            .recv()
            .await
            .ok_or(TransportError::Closed)
    }

    async fn send_signal(&self, signal: Signal) -> Result<(), TransportError> {
        let status = *self.status.borrow();
        match status {
            TunnelStatus::Online => self.outbox.send(signal).await,
            TunnelStatus::Closed => Err(TransportError::Closed),
            TunnelStatus::Connecting | TunnelStatus::Refused(_) => Err(TransportError::Unreachable),
        }
    }
}
