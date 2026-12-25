use std::collections::HashMap;

use home_secret::Secret;
use tokio::sync::Mutex;

use crate::config::Config;
use crate::credential::{RequestError, answer, parse};
use crate::github::{Token, TokenError, TokenSource};
use crate::repository::Repository;

const RENEW_BEFORE: i64 = 10 * 60;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("unknown user")]
    UnknownUser,
    #[error(transparent)]
    Request(#[from] RequestError),
    #[error("repository is not allowed for this user")]
    Repository,
    #[error(transparent)]
    Token(#[from] TokenError),
}

pub struct Broker<S> {
    config: Config,
    source: S,
    tokens: Mutex<HashMap<Repository, Token>>,
}

impl<S: TokenSource> Broker<S> {
    #[must_use]
    pub fn new(config: Config, source: S) -> Self {
        Self {
            config,
            source,
            tokens: Mutex::default(),
        }
    }

    pub async fn answer(&self, uid: u32, input: &[u8], now: i64) -> Result<Secret, Refusal> {
        let account = self.config.account(uid).ok_or(Refusal::UnknownUser)?;
        let repository = parse(input)?;
        if !account.repositories.contains(&repository) {
            return Err(Refusal::Repository);
        }
        let mut tokens = self.tokens.lock().await;
        let cached = tokens
            .get(&repository)
            .filter(|token| token.expires_at - now > RENEW_BEFORE)
            .cloned();
        let token = if let Some(token) = cached {
            token
        } else {
            let token = self.source.token(&repository, now).await?;
            tokens.insert(repository.clone(), token.clone());
            token
        };
        drop(tokens);
        tracing::info!(account = account.name, %repository, result = "issued", "token");
        Ok(answer(&token.value, token.expires_at))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const REQUEST: &[u8] = b"protocol=https\nhost=github.com\npath=o/r.git\n\n";

    #[derive(Clone, Default)]
    pub struct FakeSource {
        pub calls: Arc<AtomicUsize>,
        pub fails: bool,
    }

    impl TokenSource for FakeSource {
        async fn token(&self, repository: &Repository, now: i64) -> Result<Token, TokenError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fails {
                return Err(TokenError::Unreachable);
            }
            Ok(Token {
                value: Secret::new(format!("{}-{call}", repository.name())),
                expires_at: now + 3600,
            })
        }
    }

    pub fn config(uid: u32) -> Config {
        let text = format!(
            r#"{{"app_id":1,"installation_id":2,"accounts":[
                {{"name":"owner","uid":{uid},"repositories":["o/r"]}},
                {{"name":"other","uid":{},"repositories":["o/s"]}}]}}"#,
            uid + 1
        );
        Config::parse(text.as_bytes()).expect("config")
    }

    #[tokio::test]
    async fn a_token_is_reused_until_shortly_before_its_end() {
        let source = FakeSource::default();
        let broker = Broker::new(config(10), source.clone());
        for (now, password) in [(0, "r-0"), (2_999, "r-0"), (3_000, "r-1")] {
            let answer = broker.answer(10, REQUEST, now).await.expect("answer");
            assert!(answer.expose().contains(&format!("password={password}\n")));
        }
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn users_get_only_their_own_repositories() {
        let source = FakeSource::default();
        let broker = Broker::new(config(10), source.clone());
        assert_eq!(
            broker.answer(11, REQUEST, 0).await,
            Err(Refusal::Repository)
        );
        for uid in [0, 12] {
            assert_eq!(
                broker.answer(uid, REQUEST, 0).await,
                Err(Refusal::UnknownUser)
            );
        }
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_failure_is_not_cached() {
        let source = FakeSource {
            fails: true,
            ..FakeSource::default()
        };
        let broker = Broker::new(config(10), source.clone());
        for _ in 0..2 {
            assert_eq!(
                broker.answer(10, REQUEST, 0).await,
                Err(Refusal::Token(TokenError::Unreachable))
            );
        }
        assert_eq!(source.calls.load(Ordering::SeqCst), 2);
    }
}
