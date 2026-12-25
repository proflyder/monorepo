use std::future::Future;
use std::time::Duration;

use home_secret::Secret;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::app_key::AppKey;
use crate::repository::Repository;

pub const API: &str = "https://api.github.com";
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY: usize = 256 * 1024;
const MAX_LIFETIME: i64 = 70 * 60;
const PERMISSIONS: &[(&str, &str)] = &[
    ("contents", "write"),
    ("metadata", "read"),
    ("pull_requests", "write"),
];

#[derive(Clone, Debug)]
pub struct Token {
    pub value: Secret,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("the app key cannot be used")]
    Key,
    #[error("GitHub cannot be reached")]
    Unreachable,
    #[error("GitHub answered with status {0}")]
    Status(u16),
    #[error("GitHub sent an answer that does not parse")]
    Answer,
    #[error("GitHub granted more than was asked for")]
    TooBroad,
}

pub trait TokenSource: Send + Sync + 'static {
    fn token(
        &self,
        repository: &Repository,
        now: i64,
    ) -> impl Future<Output = Result<Token, TokenError>> + Send;
}

pub struct GitHub {
    client: reqwest::Client,
    api: String,
    installation_id: u64,
    key: AppKey,
}

#[derive(Deserialize)]
struct Answer {
    token: String,
    expires_at: String,
    permissions: Map<String, Value>,
    repositories: Vec<Granted>,
}

#[derive(Deserialize)]
struct Granted {
    full_name: String,
}

impl GitHub {
    pub fn new(
        client: reqwest::ClientBuilder,
        api: &str,
        installation_id: u64,
        key: AppKey,
    ) -> reqwest::Result<Self> {
        let client = client
            .user_agent("node-gitcred")
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            api: api.to_owned(),
            installation_id,
            key,
        })
    }
}

impl TokenSource for GitHub {
    async fn token(&self, repository: &Repository, now: i64) -> Result<Token, TokenError> {
        let assertion = self.key.assertion(now).map_err(|_| TokenError::Key)?;
        let permissions: Map<String, Value> = PERMISSIONS
            .iter()
            .map(|&(name, level)| (name.to_owned(), level.into()))
            .collect();
        let body = json!({"repositories": [repository.name()], "permissions": permissions});
        let url = format!(
            "{}/app/installations/{}/access_tokens",
            self.api, self.installation_id
        );
        let mut response = self
            .client
            .post(url)
            .bearer_auth(assertion.expose())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|_| TokenError::Unreachable)?;
        if response.status() != StatusCode::CREATED {
            return Err(TokenError::Status(response.status().as_u16()));
        }
        let mut text = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| TokenError::Unreachable)?
        {
            if text.len() + chunk.len() > MAX_BODY {
                return Err(TokenError::Answer);
            }
            text.extend_from_slice(&chunk);
        }
        let answer = serde_json::from_slice(&text).map_err(|_| TokenError::Answer)?;
        check(answer, repository, now)
    }
}

fn check(answer: Answer, repository: &Repository, now: i64) -> Result<Token, TokenError> {
    let one_repository = matches!(
        answer.repositories.as_slice(),
        [granted] if Repository::parse(&granted.full_name).as_ref() == Ok(repository)
    );
    let known_permissions = answer.permissions.iter().all(|(name, level)| {
        PERMISSIONS
            .iter()
            .any(|&(known, most)| known == name && (level == most || level == "read"))
    });
    if !one_repository || !known_permissions {
        return Err(TokenError::TooBroad);
    }
    let printable =
        |value: &str| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic());
    let expires_at = answer
        .expires_at
        .parse::<jiff::Timestamp>()
        .map_err(|_| TokenError::Answer)?
        .as_second();
    if !printable(&answer.token) || expires_at <= now || expires_at > now + MAX_LIFETIME {
        return Err(TokenError::Answer);
    }
    Ok(Token {
        value: Secret::new(answer.token),
        expires_at,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::http::HeaderMap;
    use axum::routing::post;

    use super::*;
    use crate::app_key::tests::pkcs1;

    const NOW: i64 = 1_800_000_000;

    fn repository() -> Repository {
        Repository::parse("owner/name").expect("repository")
    }

    fn answer(edit: impl FnOnce(&mut Value)) -> Result<Token, TokenError> {
        let mut value = json!({
            "token": "ghs_value",
            "expires_at": "2027-01-15T09:00:00Z",
            "permissions": {"contents": "write", "metadata": "read", "pull_requests": "write"},
            "repositories": [{"full_name": "Owner/Name"}],
        });
        edit(&mut value);
        let answer = serde_json::from_value(value).map_err(|_| TokenError::Answer)?;
        check(answer, &repository(), NOW)
    }

    #[test]
    fn a_narrow_token_is_accepted() {
        let token = answer(|_| ()).expect("token");
        assert_eq!(token.expires_at, 1_800_003_600);
        assert!(!format!("{token:?}").contains("ghs_value"));
    }

    #[test]
    fn a_broader_token_is_refused() {
        let edits: [fn(&mut Value); 5] = [
            |value| value["permissions"]["workflows"] = "write".into(),
            |value| value["permissions"]["administration"] = "read".into(),
            |value| value["permissions"]["contents"] = "admin".into(),
            |value| value["repositories"] = json!([]),
            |value| {
                value["repositories"] =
                    json!([{"full_name": "owner/name"}, {"full_name": "owner/other"}]);
            },
        ];
        for edit in edits {
            assert_eq!(answer(edit).err(), Some(TokenError::TooBroad));
        }
    }

    #[test]
    fn an_odd_token_is_refused() {
        let edits: [fn(&mut Value); 5] = [
            |value| value["expires_at"] = "soon".into(),
            |value| value["token"] = "a\npassword=b".into(),
            |value| value["token"] = "".into(),
            |value| value["expires_at"] = "2027-01-15T07:00:00Z".into(),
            |value| value["expires_at"] = "2027-01-16T08:00:00Z".into(),
        ];
        for edit in edits {
            assert_eq!(answer(edit).err(), Some(TokenError::Answer));
        }
    }

    #[tokio::test]
    async fn the_request_asks_for_one_repository_and_fixed_permissions() {
        let seen: Arc<Mutex<Vec<(HeaderMap, String)>>> = Arc::default();
        let record = Arc::clone(&seen);
        let handler = move |headers: HeaderMap, body: String| async move {
            record.lock().expect("lock").push((headers, body));
            (StatusCode::FORBIDDEN, "no")
        };
        let router = Router::new().route("/app/installations/7/access_tokens", post(handler));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let api = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await });
        home_tls::install_crypto_provider();
        let github = GitHub::new(
            reqwest::Client::builder(),
            &api,
            7,
            AppKey::from_pem(42, &pkcs1()).expect("key"),
        )
        .expect("client");
        assert_eq!(
            github.token(&repository(), NOW).await.err(),
            Some(TokenError::Status(403))
        );
        let (headers, body) = seen.lock().expect("lock").pop().expect("request");
        assert!(
            headers["authorization"]
                .to_str()
                .expect("header")
                .starts_with("Bearer ey")
        );
        assert_eq!(
            serde_json::from_str::<Value>(&body).expect("json"),
            json!({
                "repositories": ["name"],
                "permissions": {"contents": "write", "metadata": "read", "pull_requests": "write"},
            })
        );
    }
}
