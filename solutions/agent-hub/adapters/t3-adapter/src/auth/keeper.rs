use std::time::Duration;

use home_secret::Token;
use hub_protocol::port::Clock;
use tokio::sync::watch;
use tracing::{info, warn};

use super::{SignIn, SignInError, TokenRecord, TokenStore};
use crate::clock::{millis, unix_ms};
use crate::metrics::{Metrics, Outcome};
use crate::retry::Retry;
use crate::t3::{AccessToken, Credentials, T3Error};

const RENEW_AFTER: Duration = Duration::from_hours(7 * 24);
const REVOKE_AFTER: Duration = Duration::from_mins(1);
const SETTLED_AFTER: Duration = Duration::from_mins(10);
const TICK: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LONGEST_RETRY: Duration = Duration::from_mins(5);
const MAX_TO_REVOKE: usize = 4;

#[derive(Clone, Debug)]
pub struct TokenHandle {
    current: watch::Receiver<Option<AccessToken>>,
    rejected: watch::Sender<Option<i64>>,
}

impl TokenHandle {
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Option<AccessToken>> {
        self.current.clone()
    }
}

impl Credentials for TokenHandle {
    fn current(&self) -> Option<AccessToken> {
        self.current.borrow().clone()
    }

    fn reject(&self, session: i64) {
        self.rejected.send_replace(Some(session));
    }
}

#[derive(Debug)]
pub struct TokenKeeper<S, T, C> {
    sign_in: S,
    store: T,
    clock: C,
    metrics: Metrics,
    current: watch::Sender<Option<AccessToken>>,
    rejected: watch::Receiver<Option<i64>>,
    record: Option<TokenRecord>,
    retry: Retry,
}

impl<S: SignIn, T: TokenStore, C: Clock> TokenKeeper<S, T, C> {
    pub fn new(sign_in: S, store: T, clock: C, metrics: Metrics) -> (Self, TokenHandle) {
        let (current, current_reader) = watch::channel(None);
        let (rejected, rejected_reader) = watch::channel(None);
        let keeper = Self {
            sign_in,
            store,
            clock,
            metrics,
            current,
            rejected: rejected_reader,
            record: None,
            retry: Retry::new(FIRST_RETRY, LONGEST_RETRY),
        };
        let handle = TokenHandle {
            current: current_reader,
            rejected,
        };
        (keeper, handle)
    }

    pub async fn run(mut self) {
        self.record = self.store.load().unwrap_or_else(|error| {
            warn!(kind = ?error.kind(), "the stored token cannot be used");
            None
        });
        self.publish();
        loop {
            if self.needs_token() {
                self.renew().await;
            }
            self.revoke_old().await;
            tokio::select! {
                changed = self.rejected.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = tokio::time::sleep(TICK) => {}
            }
        }
    }

    fn publish(&self) {
        let now = unix_ms(&self.clock);
        let token = self
            .record
            .as_ref()
            .filter(|record| now < record.expires_at_ms)
            .map(|record| AccessToken {
                secret: Token::new(record.token.clone()),
                session: record.issued_at_ms,
            });
        self.metrics.token_expires(
            self.record
                .as_ref()
                .filter(|_| token.is_some())
                .map_or(0, |record| record.expires_at_ms / 1000),
        );
        self.current.send_replace(token);
    }

    fn rejected(&self) -> bool {
        let rejected = *self.rejected.borrow();
        rejected.is_some() && rejected == self.record.as_ref().map(|record| record.issued_at_ms)
    }

    fn needs_token(&self) -> bool {
        let now = unix_ms(&self.clock);
        self.rejected()
            || self.record.as_ref().is_none_or(|record| {
                let lifetime = record.expires_at_ms.saturating_sub(record.issued_at_ms);
                let renew_after = millis(RENEW_AFTER).min(lifetime / 2);
                now < record.issued_at_ms || now.saturating_sub(record.issued_at_ms) >= renew_after
            })
    }

    async fn renew(&mut self) {
        let age = self.record.as_ref().map_or(i64::MAX, |record| {
            unix_ms(&self.clock).saturating_sub(record.issued_at_ms)
        });
        if self.rejected() {
            self.current.send_replace(None);
        }
        if age < millis(SETTLED_AFTER) {
            self.retry.wait().await;
        } else {
            self.retry.reset();
        }
        while let Err(error) = self.replace().await {
            self.metrics.sign_in(Outcome::Failed);
            warn!(%error, "sign-in to T3 Code failed");
            self.publish_unless_rejected();
            self.retry.wait().await;
        }
        self.metrics.sign_in(Outcome::Done);
        info!("signed in to T3 Code");
    }

    fn publish_unless_rejected(&self) {
        if !self.rejected() {
            self.publish();
        }
    }

    async fn replace(&mut self) -> Result<(), SignInError> {
        let issued = self.sign_in.sign_in().await?;
        let previous = self.record.as_ref();
        let issued_at_ms = previous.map_or_else(
            || unix_ms(&self.clock),
            |record| unix_ms(&self.clock).max(record.issued_at_ms + 1),
        );
        let mut to_revoke = previous.map_or_else(Vec::new, |record| {
            let mut tokens = record.to_revoke.clone();
            tokens.push(record.token.clone());
            tokens
        });
        let surplus = to_revoke.len().saturating_sub(MAX_TO_REVOKE);
        to_revoke.drain(..surplus);
        let record = TokenRecord {
            token: issued.token.expose().to_owned(),
            issued_at_ms,
            expires_at_ms: issued_at_ms + i64::from(issued.lifetime_s) * 1000,
            to_revoke,
        };
        if let Err(error) = self.store.save(&record) {
            warn!(kind = ?error.kind(), "the new token cannot be stored");
            self.sign_in.revoke(&issued.token).await?;
            return Err(SignInError::NotStored);
        }
        self.record = Some(record);
        self.publish();
        Ok(())
    }

    async fn revoke_old(&mut self) {
        let now = unix_ms(&self.clock);
        let Some(record) = self.record.as_mut() else {
            return;
        };
        if record.to_revoke.is_empty()
            || now.saturating_sub(record.issued_at_ms) < millis(REVOKE_AFTER)
        {
            return;
        }
        let mut kept = Vec::new();
        for token in std::mem::take(&mut record.to_revoke) {
            match self.sign_in.revoke(&Token::new(token.clone())).await {
                Ok(()) | Err(SignInError::Server(T3Error::Refused)) => {}
                Err(error) => {
                    warn!(%error, "an old token is not revoked yet");
                    kept.push(token);
                }
            }
        }
        record.to_revoke = kept;
        if let Err(error) = self.store.save(record) {
            warn!(kind = ?error.kind(), "the token file cannot be updated");
        }
    }
}

#[cfg(test)]
mod tests;
