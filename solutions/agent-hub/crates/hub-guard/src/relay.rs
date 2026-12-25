use std::path::Path;
use std::sync::Arc;

use hub_identity::file::{FileError, read_private, remove, replace_private};
use hub_identity::node_key::FileNodeKey;
use hub_protocol::port::Clock;
use hub_transport::join_token::{JoinToken, JoinTokenError};
use hub_transport::tls::IdentityError;
use hub_transport::tunnel::{DEFAULT_MAX_STREAMS, RelayTunnel, TunnelConfig, TunnelStatus};
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::channel::PinnedAcceptor;
use crate::metrics::Metrics;
use crate::service::{Guard, StartError};

pub const TUNNEL_KEY_FILE: &str = "tunnel.key";
const JOIN_TOKEN_FILE: &str = "join-token";
const MAX_TOKEN_BYTES: u64 = 256;

#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Token(#[from] JoinTokenError),
    #[error(transparent)]
    Key(#[from] IdentityError),
}

pub fn store_join_token(state: &Path, text: &str) -> Result<(), RelayError> {
    let token = JoinToken::parse(text)?;
    Ok(replace_private(
        &state.join(JOIN_TOKEN_FILE),
        token.to_text().as_bytes(),
    )?)
}

fn load_join_token(state: &Path) -> Result<Option<JoinToken>, RelayError> {
    match read_private(&state.join(JOIN_TOKEN_FILE), MAX_TOKEN_BYTES) {
        Ok(content) => {
            let content = Zeroizing::new(content);
            let text = std::str::from_utf8(&content).map_err(|_| JoinTokenError)?;
            Ok(Some(JoinToken::parse(text)?))
        }
        Err(FileError::Missing(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl Guard {
    pub async fn serve<C: Clock>(
        self,
        clock: Arc<C>,
        ready: impl FnOnce(),
        stop: impl Future<Output = ()>,
    ) -> Result<(), StartError> {
        let state = self.state_directory().to_owned();
        let tunnel_key = FileNodeKey::load(&state.join(TUNNEL_KEY_FILE))?;
        let relay = self.relay();
        let config = TunnelConfig {
            relay_address: relay.address.to_string(),
            relay_key: relay.key,
            join: load_join_token(&state)?,
            max_streams: DEFAULT_MAX_STREAMS,
        };
        let node_key = self.node_key();
        let acceptor = PinnedAcceptor::new(node_key.clone()).map_err(RelayError::from)?;
        let tunnel = RelayTunnel::start(config, node_key, Arc::new(tunnel_key), clock)
            .map_err(RelayError::from)?;
        let watch = follow(tunnel.status(), self.metrics(), &state);
        let dialer = self.local_apps();
        let run = self.run(tunnel, acceptor, dialer, ready, stop);
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => return result,
            () = watch => {}
        }
        run.await
    }
}

async fn follow(mut status: watch::Receiver<TunnelStatus>, metrics: Arc<Metrics>, state: &Path) {
    loop {
        let online = *status.borrow_and_update() == TunnelStatus::Online;
        metrics.relay_connected(online);
        if online && let Err(error) = remove(&state.join(JOIN_TOKEN_FILE)) {
            tracing::warn!(%error, "the used join token is still on disk");
        }
        if status.changed().await.is_err() {
            metrics.relay_connected(false);
            return;
        }
    }
}
