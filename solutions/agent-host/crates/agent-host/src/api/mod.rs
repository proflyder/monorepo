mod cards;
mod catalog;
mod completions;
mod palette;
mod sessions;
mod speaker;
mod sse;
mod watches;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::config::ApiConfig;
use crate::host::Host;

pub use completions::failure_text;
pub use speaker::{PROBE_HEADER, failure_text as chat_failure_text};

pub const PLATFORM: &str = "agent-host";
const BODY_LIMIT: usize = 12 * 1024 * 1024;

pub struct ApiState {
    pub host: Arc<Host>,
    pub api: ApiConfig,
    pub chat: Option<Arc<home_chat::Chat>>,
    key: String,
}

pub type Shared = Arc<ApiState>;

impl ApiState {
    #[must_use]
    pub fn new(host: Host, api: ApiConfig, key: String) -> Shared {
        Self::shared(Arc::new(host), api, key)
    }

    #[must_use]
    pub fn shared(host: Arc<Host>, api: ApiConfig, key: String) -> Shared {
        Arc::new(Self {
            host,
            api,
            chat: None,
            key,
        })
    }

    #[must_use]
    pub fn with_chat(
        host: Arc<Host>,
        api: ApiConfig,
        key: String,
        chat: Arc<home_chat::Chat>,
    ) -> Shared {
        Arc::new(Self {
            host,
            api,
            chat: Some(chat),
            key,
        })
    }
}

pub fn router(state: Shared) -> Router {
    let conversations = state.chat.clone().map_or_else(Router::new, |chat| {
        let alerts = chat
            .alerts()
            .map_or_else(Router::new, |_| home_chat::alerts_router(Arc::clone(&chat)));
        home_chat::router(Arc::clone(&chat))
            .merge(alerts)
            .merge(home_chat::import_router(chat))
    });
    let protected = Router::new()
        .merge(conversations)
        .route("/v1/models", get(models))
        .route("/v1/capabilities", get(capabilities))
        .route("/v1/skills", get(catalog::skills))
        .route("/v1/toolsets", get(catalog::toolsets))
        .route("/v1/chat/completions", post(completions::chat_completions))
        .route("/api/sessions", get(sessions::list).post(sessions::create))
        .route(
            "/api/sessions/{id}",
            get(sessions::read)
                .patch(sessions::patch)
                .delete(sessions::delete),
        )
        .route("/api/sessions/{id}/messages", get(sessions::messages))
        .route("/api/chat/sessions/{id}/commands", get(palette::commands))
        .route("/api/chat/sessions/{id}/header", get(palette::header))
        .route(
            "/api/chat/messages/{id}/actions/{action}",
            post(cards::press),
        )
        .route("/v1/chat/sessions/{id}/commands", get(palette::commands))
        .route("/v1/chat/sessions/{id}/header", get(palette::header))
        .route("/v1/chat/sessions/{id}/run", post(watches::run_session))
        .route(
            "/v1/chat/messages/{id}/actions/{action}",
            post(cards::press),
        )
        .route("/api/compaction/run", post(run_compaction))
        .route("/api/watches", get(watches::list))
        .route("/api/watches/{id}/run", post(watches::run))
        .route(
            "/api/sessions/{id}/chat/stream",
            post(sessions::chat_stream),
        )
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            authorize,
        ));
    Router::new()
        .route("/health", get(health))
        .route("/v1/health", get(health))
        .route(crate::watch::mcp::PATH, post(watches::mcp))
        .merge(protected)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

async fn authorize(State(state): State<Shared>, request: Request, next: Next) -> Response {
    match bearer(request.headers()) {
        Some(token) if same(token.as_bytes(), state.key.as_bytes()) => next.run(request).await,
        _ => error(
            StatusCode::UNAUTHORIZED,
            "Invalid API key",
            "invalid_api_key",
        ),
    }
}

#[must_use]
pub fn error(status: StatusCode, message: &str, code: &str) -> Response {
    let body = json!({
        "error": { "message": message, "type": "invalid_request_error", "param": null, "code": code }
    });
    (status, axum::Json(body)).into_response()
}

async fn health(State(state): State<Shared>) -> axum::Json<Value> {
    axum::Json(json!({
        "status": "ok",
        "platform": PLATFORM,
        "version": env!("CARGO_PKG_VERSION"),
        "login": state.host.login.status(),
        "auth": state.host.login.report(),
        "instance": state.host.runtime.as_ref().map(|runtime| runtime.status()),
        "config": config_status(&state),
        "watches": state.host.watches.get().map(|watches| watches.status()),
        "alerts": state.host.alerts.get().map(|alerts| alerts.status()),
        "compaction": state.host.compactor.get().map(|compactor| compactor.status()),
        "connectors": state.host.connectors.status(),
        "tracks": state.host.tracks.get().map(|tracks| tracks.status()),
    }))
}

fn config_status(state: &Shared) -> Value {
    let mut status = state
        .host
        .reload
        .get()
        .map_or_else(|| json!({}), |reload| reload.status());
    status["ignored_fields"] = json!(state.host.config.ignored_fields);
    status
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct CompactionRequest {
    dry_run: bool,
}

async fn run_compaction(
    State(state): State<Shared>,
    axum::Json(request): axum::Json<CompactionRequest>,
) -> Response {
    let Some(compactor) = state.host.compactor.get() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "compaction is not running",
            "compaction_unavailable",
        );
    };
    let sessions = compactor.run(crate::store::now(), request.dry_run).await;
    axum::Json(json!({ "dry_run": request.dry_run, "sessions": sessions })).into_response()
}

async fn models(State(state): State<Shared>) -> axum::Json<Value> {
    axum::Json(json!({
        "object": "list",
        "data": [{
            "id": state.api.model_id,
            "object": "model",
            "created": crate::store::now() as i64,
            "owned_by": state.host.config.instance,
            "permission": [],
        }],
    }))
}

async fn capabilities(State(state): State<Shared>) -> axum::Json<Value> {
    let runner = state.host.runner.capabilities();
    axum::Json(json!({
        "object": "agent_host.capabilities",
        "platform": PLATFORM,
        "model": state.api.model_id,
        "runner": state.host.runner.kind(),
        "features": {
            "chat_completions": true,
            "chat_completions_streaming": true,
            "sessions": true,
            "session_chat_stream": true,
            "shared_chats": state.chat.is_some(),
            "chat_commands": state.chat.is_some(),
            "chat_headers": state.chat.is_some(),
            "chat_suggestions": state.chat.is_some(),
            "skills": true,
            "toolsets": true,
            "run_submission": false,
            "responses": false,
            "cancel": runner.cancel,
        },
    }))
}
