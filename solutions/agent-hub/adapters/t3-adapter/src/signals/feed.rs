use std::sync::Arc;
use std::time::Duration;

use home_sqlite::SqliteError;
use hub_protocol::port::Clock;
use tokio::sync::{Notify, watch};
use tracing::{info, warn};

use super::{Quiet, SignalStore};
use crate::clock::{millis, unix_ms};
use crate::metrics::{Metrics, Outcome};
use crate::retry::Retry;
use crate::t3::{
    AccessToken, Detail, EventFeed, FeedItem, Milestone, RunReader, Subscription as _, T3Error,
    Topic,
};

const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(30);
const RUN_READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
enum FeedError {
    #[error(transparent)]
    T3(#[from] T3Error),
    #[error(transparent)]
    Store(#[from] SqliteError),
}

#[derive(Debug)]
pub struct Feed<F, C> {
    pub topic: Topic,
    pub events: Arc<F>,
    pub sessions: watch::Receiver<Option<AccessToken>>,
    pub store: Arc<SignalStore>,
    pub clock: Arc<C>,
    pub metrics: Metrics,
    pub quiet: Quiet,
    pub check: Arc<Notify>,
    pub queued: Arc<Notify>,
}

impl<F: EventFeed + RunReader, C: Clock> Feed<F, C> {
    pub async fn run(mut self) {
        let mut retry = Retry::new(FIRST_RETRY, LONGEST_RETRY);
        while self.sessions.wait_for(Option::is_some).await.is_ok() {
            match self.follow(&mut retry).await {
                Ok(()) => info!(topic = self.topic.as_str(), "the token changed"),
                Err(error) => {
                    warn!(topic = self.topic.as_str(), %error, "the event stream ended");
                    retry.wait().await;
                }
            }
        }
    }

    async fn follow(&mut self, retry: &mut Retry) -> Result<(), FeedError> {
        let cursor = self.store.cursor(self.topic).await?;
        let resumes = cursor.is_some();
        let opened = self.events.subscribe(self.topic, cursor).await;
        self.metrics
            .stream(self.topic.as_str(), Outcome::of(&opened));
        if resumes && matches!(opened, Err(T3Error::Refused)) {
            self.store.move_cursor(self.topic, None).await?;
        }
        let mut subscription = opened?;
        loop {
            let item = tokio::select! {
                changed = self.sessions.changed() => {
                    if changed.is_err() || self.sessions.borrow().is_some() {
                        return Ok(());
                    }
                    return Err(T3Error::Unauthorized.into());
                }
                item = subscription.next() => item?,
            };
            retry.reset();
            self.take(item).await?;
        }
    }

    async fn take(&self, item: FeedItem) -> Result<(), FeedError> {
        match item {
            FeedItem::Opened { cursor, truncated } => {
                info!(topic = self.topic.as_str(), truncated, "following events");
                self.keep(cursor).await?;
                self.check.notify_one();
            }
            FeedItem::Position { cursor } => self.keep(cursor).await?,
            FeedItem::Unreadable { cursor } => {
                warn!(topic = self.topic.as_str(), "an event was not understood");
                self.metrics.unreadable_event();
                self.keep(cursor).await?;
                self.check.notify_one();
            }
            FeedItem::Milestone { cursor, milestone } => {
                let milestone = self.without_short_turn(milestone).await;
                let now = unix_ms(&*self.clock);
                let change = self.store.apply(self.topic, cursor, milestone, now).await?;
                self.metrics.signals_dropped(change.dropped);
                if change.queued > 0 {
                    self.metrics.signals_queued(change.queued);
                    self.queued.notify_one();
                }
                if change.check {
                    self.check.notify_one();
                }
            }
        }
        Ok(())
    }

    async fn without_short_turn(&self, milestone: Milestone) -> Milestone {
        if milestone.detail != Detail::Completed || !self.was_short(&milestone).await {
            return milestone;
        }
        self.metrics.short_turn();
        Milestone {
            detail: Detail::Ended,
            ..milestone
        }
    }

    async fn was_short(&self, milestone: &Milestone) -> bool {
        let Some(run) = &milestone.run else {
            return false;
        };
        let read = self.events.started_at_ms(&milestone.thread, run);
        match tokio::time::timeout(RUN_READ_TIMEOUT, read).await {
            Ok(Ok(Some(started))) => {
                let lasted = milestone.occurred_at_ms.saturating_sub(started);
                (0..millis(self.quiet.shortest_turn)).contains(&lasted)
            }
            Ok(Ok(None)) => false,
            Ok(Err(error)) => {
                warn!(%error, "the length of a turn is unknown");
                false
            }
            Err(_) => {
                warn!("the length of a turn was not read in time");
                false
            }
        }
    }

    async fn keep(&self, cursor: Option<String>) -> Result<(), SqliteError> {
        if cursor.is_some() {
            self.store.move_cursor(self.topic, cursor).await?;
        }
        Ok(())
    }
}
