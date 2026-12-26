use std::sync::Arc;
use std::time::Duration;

use home_sqlite::SqliteError;
use hub_protocol::adapter::__buffa::oneof::guard_to_adapter::Body;
use hub_protocol::adapter::AdapterSignal;
use hub_protocol::port::Clock;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tracing::{info, warn};

use super::{GuardSocket, Link, LinkError};
use crate::clock::unix_ms;
use crate::metrics::Metrics;
use crate::retry::Retry;
use crate::signals::{Next, QueuedSignal, Quiet, SignalStore};

const ACK_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
enum UplinkError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Store(#[from] SqliteError),
}

#[derive(Debug)]
pub struct SignalUplink<C> {
    pub socket: GuardSocket,
    pub store: Arc<SignalStore>,
    pub clock: Arc<C>,
    pub metrics: Metrics,
    pub quiet: Quiet,
    pub check: Arc<Notify>,
    pub queued: Arc<Notify>,
}

impl<C: Clock> SignalUplink<C> {
    pub async fn run(self) {
        let mut retry = Retry::new(FIRST_RETRY, LONGEST_RETRY);
        loop {
            let result = match self.socket.dial().await {
                Ok(link) => {
                    info!("connected to the guard");
                    self.metrics.guard_connected(true);
                    let result = self.serve(link, &mut retry).await;
                    self.metrics.guard_connected(false);
                    result
                }
                Err(error) => Err(error.into()),
            };
            if let Err(error) = result {
                warn!(%error, "no connection to the guard");
            }
            retry.wait().await;
        }
    }

    async fn serve<S>(&self, mut link: Link<S>, retry: &mut Retry) -> Result<(), UplinkError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let mut request_id = 0;
        loop {
            let now = unix_ms(&*self.clock);
            let change = self.store.trim(now).await?;
            self.metrics.signals_dropped(change.dropped);
            if change.check {
                self.check.notify_one();
            }
            let held = match self.store.next(now, self.quiet.answered_within).await? {
                Next::Ready(signal) => {
                    request_id += 1;
                    let id = signal.id.clone();
                    link.send(request_id, message(signal).into()).await?;
                    acknowledged(&mut link, &id).await?;
                    self.store.delivered(id).await?;
                    self.metrics.signal_delivered();
                    retry.reset();
                    continue;
                }
                Next::Held(left) => Some(left),
                Next::Empty => None,
            };
            tokio::select! {
                () = self.queued.notified() => {}
                () = after(held) => {}
                message = link.receive() => {
                    message?;
                    return Err(LinkError::OutOfPlace.into());
                }
            }
        }
    }
}

async fn after(held: Option<Duration>) {
    match held {
        Some(left) => tokio::time::sleep(left).await,
        None => std::future::pending().await,
    }
}

async fn acknowledged<S>(link: &mut Link<S>, id: &[u8]) -> Result<(), LinkError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let message = tokio::time::timeout(ACK_TIMEOUT, link.receive())
        .await
        .map_err(|_| LinkError::Timeout)??;
    match message.body {
        Some(Body::SignalAck(ack)) if ack.signal_id == id => Ok(()),
        _ => Err(LinkError::OutOfPlace),
    }
}

fn message(signal: QueuedSignal) -> AdapterSignal {
    AdapterSignal {
        signal_id: signal.id,
        kind: signal.kind.into(),
        r#ref: signal.reference,
        occurred_at_unix_ms: signal.occurred_at_ms,
        ..AdapterSignal::default()
    }
}
