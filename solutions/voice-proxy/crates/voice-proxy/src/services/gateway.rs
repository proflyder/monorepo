use std::time::Duration;

use serde_json::Value;
use voice_contract::{ResultRequest, ResultResponse, UtteranceRequest, UtteranceResponse};

use super::TokenProvider;
use crate::domain::profile::Profile;

pub const UTTERANCE_PATH: &str = "/v1/voice/utterance";
pub const RESULT_PATH: &str = "/v1/voice/result";

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("gateway URL is not configured")]
    NotConfigured,
    #[error("gateway request failed: {0}")]
    Request(#[source] reqwest::Error),
    #[error("gateway returned HTTP {0}")]
    Status(u16),
    #[error("gateway request could not be encoded")]
    Encode,
    #[error("gateway response is not valid JSON")]
    Decode,
}

impl GatewayError {
    #[must_use]
    pub fn may_have_acted(&self) -> bool {
        match self {
            Self::NotConfigured | Self::Encode | Self::Status(_) => false,
            Self::Request(error) => !(error.is_connect() || error.is_builder()),
            Self::Decode => true,
        }
    }
}

pub struct Gateway {
    base_url: String,
    timeout: Duration,
    token: TokenProvider,
    client: reqwest::Client,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Gateway")
            .field("base_url", &self.base_url)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Gateway {
    pub fn new(
        base_url: &str,
        token: TokenProvider,
        timeout: Duration,
    ) -> Result<Self, GatewayError> {
        let _already_installed = rustls::crypto::ring::default_provider().install_default();
        let timeout = if timeout.is_zero() {
            Duration::from_secs(5)
        } else {
            timeout
        };
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout / 2)
            .build()
            .map_err(GatewayError::Request)?;
        Ok(Self {
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            timeout,
            token,
            client,
        })
    }

    pub async fn utterance(
        &self,
        text: &str,
        profile: Profile,
    ) -> Result<UtteranceResponse, GatewayError> {
        let body = UtteranceRequest {
            text: text.to_owned(),
            profile: profile.as_str().to_owned(),
        };
        let value = self.post(UTTERANCE_PATH, &body, self.timeout).await?;
        value
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or(GatewayError::Decode)
    }

    pub async fn result(
        &self,
        thread_id: &str,
        after_seq: i64,
        wait_seconds: u64,
    ) -> Result<ResultResponse, GatewayError> {
        let wait = wait_seconds.max(1);
        let body = ResultRequest {
            thread_id: thread_id.to_owned(),
            after_seq,
            wait_seconds: i32::try_from(wait).unwrap_or(i32::MAX),
        };
        let value = self
            .post(RESULT_PATH, &body, self.timeout + Duration::from_secs(wait))
            .await?;
        Ok(value
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or(ResultResponse {
                status: String::new(),
                speech: None,
                text: None,
                completed_seq: None,
            }))
    }

    async fn post<B>(
        &self,
        path: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<Option<Value>, GatewayError>
    where
        B: serde::Serialize + Sync,
    {
        if self.base_url.is_empty() {
            return Err(GatewayError::NotConfigured);
        }
        let payload = serde_json::to_vec(body).map_err(|_| GatewayError::Encode)?;
        let response = self
            .client
            .post(format!("{}{path}", self.base_url))
            .timeout(timeout)
            .bearer_auth((self.token)())
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(payload)
            .send()
            .await
            .map_err(GatewayError::Request)?;
        let status = response.status();
        if !status.is_success() {
            return Err(GatewayError::Status(status.as_u16()));
        }
        let bytes = response.bytes().await.map_err(GatewayError::Request)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| GatewayError::Decode)?;
        Ok(value.is_object().then_some(value))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{Value, json};
    use voice_contract::Route;

    use super::{Gateway, GatewayError};
    use crate::domain::profile::Profile;

    type Calls = Arc<std::sync::Mutex<Vec<(String, String, Value)>>>;

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!("http://{address}")
    }

    fn client(base: &str) -> Gateway {
        Gateway::new(
            base,
            Arc::new(|| "gateway-token".to_owned()),
            Duration::from_secs(2),
        )
        .expect("client")
    }

    fn voice_app(calls: Calls) -> Router {
        Router::new()
            .route("/v1/voice/utterance", post(utterance))
            .route("/v1/voice/result", post(result))
            .with_state(calls)
    }

    async fn utterance(
        State(calls): State<Calls>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let auth = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned();
        calls
            .lock()
            .expect("lock")
            .push(("/v1/voice/utterance".to_owned(), auth, body));
        Json(
            json!({"route": "bb", "ok": true, "threadId": "thr_1", "afterSeq": 7, "speech": "Передал."}),
        )
    }

    async fn result(Json(body): Json<Value>) -> Json<Value> {
        assert_eq!(body["threadId"], "thr_1");
        assert_eq!(body["afterSeq"], 7);
        Json(json!({"status": "done", "speech": "Готово.", "completedSeq": 9}))
    }

    #[tokio::test]
    async fn utterance_posts_text_profile_and_bearer() {
        let calls: Calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let base = serve(voice_app(calls.clone())).await;
        let response = client(&base)
            .utterance("проверь", Profile::Work)
            .await
            .expect("utterance");
        assert_eq!(response.route, Route::Bb);
        assert_eq!(response.thread_id.as_deref(), Some("thr_1"));
        let calls = calls.lock().expect("lock");
        assert_eq!(calls[0].1, "Bearer gateway-token");
        assert_eq!(calls[0].2, json!({"text": "проверь", "profile": "work"}));
    }

    #[tokio::test]
    async fn result_decodes_the_typed_contract() {
        let calls: Calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let base = serve(voice_app(calls)).await;
        let gateway = client(&base);
        let result = gateway.result("thr_1", 7, 1).await.expect("result");
        assert_eq!(result.completed_seq, Some(9));
    }

    #[tokio::test]
    async fn a_non_object_response_may_follow_a_delivered_phrase() {
        let app = Router::new().route(
            "/v1/voice/utterance",
            post(|| async { Json(json!(["not", "an", "object"])) }),
        );
        let base = serve(app).await;
        let error = client(&base)
            .utterance("x", Profile::Work)
            .await
            .expect_err("array");
        assert!(matches!(error, GatewayError::Decode));
        assert!(error.may_have_acted());
    }

    #[tokio::test]
    async fn a_connect_timeout_is_told_apart_from_a_read_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let gateway = |scheme: &str| {
            Gateway::new(
                &format!("{scheme}://{address}"),
                Arc::new(|| "token".to_owned()),
                Duration::from_millis(600),
            )
            .expect("client")
        };
        for (scheme, connecting) in [("https", true), ("http", false)] {
            let error = gateway(scheme)
                .utterance("x", Profile::Work)
                .await
                .expect_err("timeout");
            let GatewayError::Request(source) = &error else {
                panic!("{scheme}: {error:?}");
            };
            assert!(source.is_timeout(), "{scheme}: {source:?}");
            assert_eq!(source.is_connect(), connecting, "{scheme}: {source:?}");
            assert_eq!(error.may_have_acted(), !connecting, "{scheme}");
        }
    }

    #[tokio::test]
    async fn a_non_2xx_is_an_error() {
        let app = Router::new().route(
            "/v1/voice/utterance",
            post(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        );
        let base = serve(app).await;
        let error = client(&base)
            .utterance("x", Profile::Work)
            .await
            .expect_err("503");
        assert!(matches!(error, GatewayError::Status(503)));
        assert!(!error.may_have_acted());
    }
}
