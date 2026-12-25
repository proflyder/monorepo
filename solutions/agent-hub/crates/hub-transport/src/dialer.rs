use std::time::Duration;

use hub_protocol::key::NodeId;
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};

use crate::backoff::Backoff;
use crate::{RelayDialer, TransportError, socket};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub struct TcpRelayDialer {
    address: String,
    hold: Duration,
}

impl TcpRelayDialer {
    #[must_use]
    pub const fn new(address: String, hold: Duration) -> Self {
        Self { address, hold }
    }
}

impl RelayDialer for TcpRelayDialer {
    type Stream = TcpStream;

    async fn dial(&self, _: &NodeId) -> Result<TcpStream, TransportError> {
        let deadline = Instant::now() + self.hold;
        let mut backoff = Backoff::default();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if let Some(stream) = connect(&self.address, remaining.min(CONNECT_TIMEOUT)).await {
                return Ok(stream);
            }
            let delay = backoff.next_delay();
            if Instant::now() + delay >= deadline {
                return Err(TransportError::Unreachable);
            }
            sleep(delay).await;
        }
    }
}

pub(crate) async fn connect(address: &str, limit: Duration) -> Option<TcpStream> {
    let stream = timeout(limit, TcpStream::connect(address))
        .await
        .ok()?
        .ok()?;
    socket::prepare(&stream).ok()?;
    Some(stream)
}
