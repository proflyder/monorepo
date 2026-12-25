use std::sync::Arc;
use std::time::Duration;

use home_sqlite::SqliteError;
use hub_protocol::port::Clock;
use tokio::sync::Notify;
use tracing::{info, warn};

use super::SignalStore;
use crate::clock::unix_ms;
use crate::metrics::{Metrics, Outcome};
use crate::retry::Retry;
use crate::t3::{T3Error, ThreadReader};

const SETTLE: Duration = Duration::from_secs(2);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_mins(1);
const MAX_READS: usize = 64;

#[derive(Debug, thiserror::Error)]
enum CheckError {
    #[error(transparent)]
    T3(#[from] T3Error),
    #[error(transparent)]
    Store(#[from] SqliteError),
}

#[derive(Debug)]
pub struct ThreadCheck<R, C> {
    pub threads: Arc<R>,
    pub store: Arc<SignalStore>,
    pub clock: Arc<C>,
    pub metrics: Metrics,
    pub wanted: Arc<Notify>,
    pub queued: Arc<Notify>,
}

impl<R: ThreadReader, C: Clock> ThreadCheck<R, C> {
    pub async fn run(self) {
        let mut retry = Retry::new(FIRST_RETRY, LONGEST_RETRY);
        loop {
            self.wanted.notified().await;
            tokio::time::sleep(SETTLE).await;
            loop {
                let result = self.compare().await;
                self.metrics.thread_check(Outcome::of(&result));
                match result {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        warn!(%error, "the thread list was not compared");
                        retry.wait().await;
                    }
                }
            }
            retry.reset();
        }
    }

    async fn compare(&self) -> Result<bool, CheckError> {
        let revision = self.store.revision().await?;
        let waiting = self.threads.waiting().await?;
        let differences = self.store.differences(revision, waiting).await?;
        let found = differences.threads.len();
        let mut settled = 0;
        for thread in differences.threads.into_iter().take(MAX_READS) {
            let state = match self.threads.state(&thread).await {
                Ok(state) => state,
                Err(T3Error::Refused) => continue,
                Err(error) => return Err(error.into()),
            };
            let now = unix_ms(&*self.clock);
            let change = self
                .store
                .settle(differences.revision, thread, state, now)
                .await?;
            self.metrics.signals_dropped(change.dropped);
            if change.check {
                self.wanted.notify_one();
            }
            if change.queued > 0 {
                settled += 1;
                self.metrics.signals_queued(change.queued);
                self.queued.notify_one();
            }
        }
        info!(found, settled, "compared with the thread list");
        Ok(found > MAX_READS && settled > 0)
    }
}
