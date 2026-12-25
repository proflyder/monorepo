use std::sync::Arc;
use std::time::Duration;

use home_sqlite::SqliteError;
use hub_protocol::port::Clock;
use tokio::sync::{Notify, watch};
use tracing::{info, warn};

use super::SignalStore;
use crate::clock::unix_ms;
use crate::metrics::{Metrics, Outcome};
use crate::retry::Retry;
use crate::t3::{AccessToken, EventFeed, FeedItem, Subscription as _, T3Error, Topic};

const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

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
    pub check: Arc<Notify>,
    pub queued: Arc<Notify>,
}

impl<F: EventFeed, C: Clock> Feed<F, C> {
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

    async fn keep(&self, cursor: Option<String>) -> Result<(), SqliteError> {
        if cursor.is_some() {
            self.store.move_cursor(self.topic, cursor).await?;
        }
        Ok(())
    }
}
