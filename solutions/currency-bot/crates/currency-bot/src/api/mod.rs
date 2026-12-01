mod error;
mod history;
mod json;

use std::sync::Arc;
use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use home_secret::Token;

use crate::domain::clock::Clock;
use crate::domain::texts;
use crate::metrics::Metrics;
use crate::pipeline::{BoxFuture, Pipeline};
use crate::store::Store;

pub use error::ErrorEnvelope;

pub trait Readiness: Send + Sync {
    fn check(&self) -> BoxFuture<'static, Result<(), String>>;
}

pub struct StoreReadiness {
    store: Arc<Store>,
}

impl StoreReadiness {
    #[must_use]
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

impl Readiness for StoreReadiness {
    fn check(&self) -> BoxFuture<'static, Result<(), String>> {
        let store = Arc::clone(&self.store);
        Box::pin(async move { store.ping().map_err(|error| error.to_string()) })
    }
}

pub struct AlwaysReady;

impl Readiness for AlwaysReady {
    fn check(&self) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

pub struct NeverReady;

impl Readiness for NeverReady {
    fn check(&self) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Err("database is unavailable".to_owned()) })
    }
}

pub struct ApiState {
    pub token: Token,
    pub default_chat: String,
    pub pipeline: Arc<Pipeline>,
    pub store: Arc<Store>,
    pub metrics: Arc<Metrics>,
    pub clock: Arc<dyn Clock>,
    pub readiness: Arc<dyn Readiness>,
}

impl std::fmt::Debug for ApiState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiState")
            .field("default_chat", &self.default_chat)
            .finish_non_exhaustive()
    }
}

pub fn api_router(state: Arc<ApiState>) -> Router {
    let protected = Router::new()
        .route(
            "/api/history",
            get(history::history).delete(history::delete_history),
        )
        .route("/api/latest", get(history::latest))
        .route("/api/trigger", post(history::trigger))
        .route("/api/render", get(history::render))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_auth,
        ));
    let open = Router::new()
        .route("/", get(root))
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics));
    open.merge(protected)
        .layer(middleware::from_fn_with_state(Arc::clone(&state), observe))
        .with_state(state)
}

async fn root() -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=UTF-8")],
        texts::ROOT_BODY,
    )
        .into_response()
}

async fn healthz() -> Response {
    Json(serde_json::json!({ "status": "ok" })).into_response()
}

async fn readyz(State(state): State<Arc<ApiState>>) -> Response {
    match state.readiness.check().await {
        Ok(()) => Json(serde_json::json!({ "status": "ready" })).into_response(),
        Err(error) => {
            tracing::error!(%error, "readiness check failed");
            (
                http::StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "status": "unavailable" })),
            )
                .into_response()
        }
    }
}

async fn metrics(State(state): State<Arc<ApiState>>) -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        state.metrics.encode(),
    )
        .into_response()
}

async fn require_auth(
    State(state): State<Arc<ApiState>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_owned();
    let authorization = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    let authorized = authorization
        .map(str::trim)
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .is_some_and(|token| !token.is_empty() && state.token.ct_eq(token));
    if !authorized {
        tracing::warn!(path, "missing or invalid api token");
        return error::unauthorized(&state, &path);
    }
    next.run(request).await
}

async fn observe(State(state): State<Arc<ApiState>>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    let route = matched_route(&path);
    state.metrics.observe_http(route, status);
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if status >= 400 {
        tracing::warn!(
            event = "http_request",
            http_method = %method,
            http_path = path,
            http_status = status,
            duration_ms,
            "http request"
        );
    } else {
        tracing::info!(
            event = "http_request",
            http_method = %method,
            http_path = path,
            http_status = status,
            duration_ms,
            "http request"
        );
    }
    response
}

fn matched_route(path: &str) -> &'static str {
    match path {
        "/" => "/",
        "/healthz" => "/healthz",
        "/readyz" => "/readyz",
        "/metrics" => "/metrics",
        "/api/history" => "/api/history",
        "/api/latest" => "/api/latest",
        "/api/trigger" => "/api/trigger",
        "/api/render" => "/api/render",
        _ => "other",
    }
}
