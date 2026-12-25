use std::sync::Arc;
use std::time::Duration;

use hub_identity::signer::Signer;
use hub_protocol::port::Clock;
use hub_protocol::tunnel::ErrorCode;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

use super::TunnelStatus;
use super::outbox::Outgoing;
use super::session::{Handshake, Session, SessionError};
use super::wake;
use crate::backoff::{Backoff, jittered};
use crate::link::LinkStream;

const REFUSED_DELAY: Duration = Duration::from_secs(30);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
const STABLE: Duration = Duration::from_secs(10);
const MAX_FINISHING: usize = 4;
const FINISH_GRACE: Duration = Duration::from_secs(60);

pub(super) struct Supervisor<N, C> {
    pub(super) handshake: Handshake<N>,
    pub(super) streams: mpsc::Sender<LinkStream>,
    pub(super) signals: mpsc::Receiver<Outgoing>,
    pub(super) status: watch::Sender<TunnelStatus>,
    pub(super) redial: Arc<Notify>,
    pub(super) stop: CancellationToken,
    pub(super) clock: Arc<C>,
}

enum End {
    Redial,
    Drain(Duration),
    Failed(SessionError),
    Stop,
}

impl<N: Signer, C: Clock> Supervisor<N, C> {
    pub(super) async fn run(mut self) {
        let mut backoff = Backoff::default();
        let mut finishing = JoinSet::new();
        while !self.stop.is_cancelled() {
            self.status.send_replace(TunnelStatus::Connecting);
            let connected = tokio::select! {
                connected = self.handshake.connect() => connected,
                () = self.redial.notified() => continue,
                () = self.stop.cancelled() => break,
            };
            let error = match connected {
                Ok(session) => {
                    let started = Instant::now();
                    let end = self.serve(session, &mut finishing).await;
                    let stable = started.elapsed() >= STABLE;
                    if stable {
                        backoff.reset();
                    }
                    match end {
                        End::Redial => continue,
                        End::Drain(_) if stable => continue,
                        End::Drain(_) => SessionError::Lost,
                        End::Stop => break,
                        End::Failed(error) => error,
                    }
                }
                Err(error) => error,
            };
            self.wait(error, &mut backoff).await;
            while finishing.try_join_next().is_some() {}
        }
        while finishing.join_next().await.is_some() {}
        self.status.send_replace(TunnelStatus::Closed);
    }

    async fn serve(&mut self, mut session: Session, finishing: &mut JoinSet<()>) -> End {
        self.handshake.join = None;
        self.status.send_replace(TunnelStatus::Online);
        tracing::info!("tunnel is online");
        let end = tokio::select! {
            drained = session.until_drained(&self.streams, &mut self.signals) => {
                drained.map_or_else(End::Failed, End::Drain)
            }
            () = self.redial.notified() => End::Redial,
            () = wake::after_sleep(self.clock.as_ref()) => End::Redial,
            () = self.stop.cancelled() => End::Stop,
        };
        let grace = match end {
            End::Drain(grace) => grace,
            End::Stop => FINISH_GRACE,
            End::Redial | End::Failed(_) => return end,
        };
        if finishing.len() >= MAX_FINISHING {
            return end;
        }
        let finish = session.finish(self.streams.clone());
        finishing.spawn(async move {
            let _expired = timeout(grace, finish).await;
        });
        end
    }

    async fn wait(&self, error: SessionError, backoff: &mut Backoff) {
        let delay = match error {
            SessionError::Lost => backoff.next_delay(),
            SessionError::WrongRelay => {
                tracing::error!("the relay does not hold the pinned key");
                jittered(REFUSED_DELAY)
            }
            SessionError::Refused { code, retry_after } => {
                tracing::warn!(?code, "the relay refused the tunnel");
                self.status.send_replace(TunnelStatus::Refused(code));
                refusal_delay(code, retry_after)
            }
        };
        tokio::select! {
            () = sleep(delay) => {}
            () = self.redial.notified() => {}
            () = wake::after_sleep(self.clock.as_ref()) => {}
            () = self.stop.cancelled() => {}
        }
    }
}

fn refusal_delay(code: ErrorCode, retry_after: Duration) -> Duration {
    if code == ErrorCode::ERROR_CODE_RATE_LIMITED {
        retry_after.clamp(Duration::from_secs(1), MAX_RETRY_AFTER)
    } else {
        jittered(REFUSED_DELAY)
    }
}
