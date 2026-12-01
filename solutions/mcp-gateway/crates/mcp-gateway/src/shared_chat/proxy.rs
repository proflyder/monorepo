use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, Response, StatusCode, header};
use axum::routing::{any, post};
use home_app_auth::{Module, Principal};
use serde_json::json;

use crate::assistants::Upstream;

pub const ALERTS_PATH: &str = "/v1/chat/alerts";
pub const MAX_FORWARDED_BODY: usize = 32 << 20;
const FORWARDED_REQUEST_HEADERS: [HeaderName; 2] = [header::CONTENT_TYPE, header::ACCEPT];
const FORWARDED_RESPONSE_HEADERS: [HeaderName; 4] = [
    header::CONTENT_TYPE,
    header::CACHE_CONTROL,
    header::CONTENT_DISPOSITION,
    header::CONTENT_LENGTH,
];

pub struct ChatProxy {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl ChatProxy {
    pub fn new(upstream: &Upstream) -> Result<Self, String> {
        Ok(Self {
            http: super::http_client()?,
            base: super::base_url(&upstream.url),
            token: upstream.token.clone(),
        })
    }

    async fn forward(&self, request: Request) -> Result<Response<Body>, String> {
        let (parts, body) = request.into_parts();
        let target = format!(
            "{}{}",
            self.base,
            parts.uri.path_and_query().map_or("/", |path| path.as_str())
        );
        let bytes = axum::body::to_bytes(body, MAX_FORWARDED_BODY)
            .await
            .map_err(|error| format!("request body: {error}"))?;
        let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
            .map_err(|error| format!("method: {error}"))?;
        let mut outgoing = self
            .http
            .request(method, target)
            .bearer_auth(&self.token)
            .body(bytes);
        if !alerts_granted(parts.extensions.get::<Principal>()) {
            outgoing = outgoing.header(home_chat::ALERTS_HIDDEN_HEADER, "1");
        }
        for name in FORWARDED_REQUEST_HEADERS {
            if let Some(value) = parts.headers.get(&name) {
                outgoing = outgoing.header(name.as_str(), value.as_bytes());
            }
        }
        let upstream = outgoing
            .send()
            .await
            .map_err(|error| format!("upstream: {}", error.without_url()))?;
        Ok(relay_response(upstream))
    }
}

fn alerts_granted(principal: Option<&Principal>) -> bool {
    principal.is_some_and(|principal| principal.allows(Module::Alerts))
}

fn relay_response(upstream: reqwest::Response) -> Response<Body> {
    let mut builder = Response::builder().status(upstream.status().as_u16());
    for name in FORWARDED_RESPONSE_HEADERS {
        if let Some(value) = upstream.headers().get(name.as_str()) {
            builder = builder.header(name, value.as_bytes());
        }
    }
    let stream = futures::stream::unfold(upstream, |mut upstream| async move {
        match upstream.chunk().await {
            Ok(Some(chunk)) => Some((Ok::<_, std::io::Error>(chunk), upstream)),
            Ok(None) => None,
            Err(error) => Some((Err(std::io::Error::other(error.without_url())), upstream)),
        }
    });
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| unavailable())
}

fn unavailable() -> Response<Body> {
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"code": "chat_upstream_unavailable"}).to_string(),
        ))
        .unwrap_or_default()
}

pub fn router(proxy: Arc<ChatProxy>) -> Router {
    Router::new()
        .route("/v1/chat/{*rest}", any(forward))
        .with_state(proxy)
}

pub fn alerts_router<S: Clone + Send + Sync + 'static>(proxy: Arc<ChatProxy>) -> Router<S> {
    Router::new()
        .route(ALERTS_PATH, post(forward))
        .with_state(proxy)
}

async fn forward(State(proxy): State<Arc<ChatProxy>>, request: Request) -> Response<Body> {
    match proxy.forward(request).await {
        Ok(response) => response,
        Err(reason) => {
            tracing::warn!(
                event = "chat_proxy_failed",
                reason = reason.as_str(),
                "chat proxy failed"
            );
            unavailable()
        }
    }
}
