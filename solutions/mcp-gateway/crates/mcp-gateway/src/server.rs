use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, Response, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use axum::routing::{any, any_service, get};
use futures::stream::{self, StreamExt as _};
use home_app_auth::{AccessClient, Module};
use http_body_util::BodyExt as _;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::Value;
use tower::Service;

use crate::mcp::GatewayHandler;
use crate::metrics::SharedMetrics;
use crate::tools::{Deps, ToolGroup};

pub const MCP_REALM: &str = "mcp-gateway";
pub const VOICE_REALM: &str = "mcp-gateway-voice";
pub const APP_REALM: &str = "home-app";
pub const ALERTS_REALM: &str = "home-alerts";

const MAX_MCP_BODY: usize = 4 << 20;

#[derive(Clone)]
pub struct AccessBinding {
    pub client: Arc<AccessClient>,
}

pub struct Options {
    pub auth_token: String,
    pub voice_token: Option<String>,
    pub voice: Option<Router<ObserveState>>,
    pub access: Option<AccessBinding>,
    pub system: Option<Arc<crate::system::Dashboard>>,
    pub assistants: Option<Arc<crate::assistants::Assistants>>,
    pub chat_alerts: Option<ChatAlerts>,
    pub groups: Vec<Arc<dyn ToolGroup>>,
    pub deps: Arc<Deps>,
    pub metrics: SharedMetrics,
    pub version: String,
    pub ready: bool,
}

pub struct ChatAlerts {
    pub token: String,
    pub proxy: Arc<crate::shared_chat::proxy::ChatProxy>,
}

#[derive(Clone)]
struct Auth {
    token: String,
    realm: &'static str,
}

pub fn router(options: Options) -> Router {
    let handler = GatewayHandler::new(Arc::clone(&options.deps), &options.groups, options.version);
    let config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_json_response(false);
    let service = StreamableHttpService::new(
        move || Ok(handler.new_session()),
        Arc::new(LocalSessionManager::default()),
        config,
    );

    let mcp = Router::new()
        .route("/mcp", any_service(McpService { inner: service }))
        .route_layer(middleware::from_fn_with_state(
            Auth {
                token: options.auth_token,
                realm: MCP_REALM,
            },
            require_bearer,
        ));

    let mut app = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .merge(mcp);

    let state = ObserveState {
        metrics: options.metrics,
        ready: options.ready,
    };

    if let Some(token) = options.voice_token {
        let voice = options
            .voice
            .unwrap_or_else(|| Router::new().route("/v1/voice/{*rest}", any(voice_stub)));
        let voice = voice.route_layer(middleware::from_fn_with_state(
            Auth {
                token,
                realm: VOICE_REALM,
            },
            require_bearer,
        ));
        app = app.merge(voice);
    }

    if let Some(ChatAlerts { token, proxy }) = options.chat_alerts {
        let alerts = crate::shared_chat::proxy::alerts_router(proxy).route_layer(
            middleware::from_fn_with_state(
                Auth {
                    token,
                    realm: ALERTS_REALM,
                },
                require_bearer,
            ),
        );
        app = app.merge(alerts);
    }

    if let Some(access) = options.access {
        let gated = |routes: Router<ObserveState>, module: Module| {
            routes.route_layer(middleware::from_fn_with_state(
                AppAccess {
                    binding: access.clone(),
                    module,
                    realm: APP_REALM,
                },
                require_app,
            ))
        };
        let mut surface = Router::new();
        if let Some(dashboard) = options.system {
            surface = surface.merge(
                gated(crate::system::router(dashboard), Module::System)
                    .layer(middleware::from_fn(crate::system::hud_cors)),
            );
        }
        if let Some(assistants) = options.assistants {
            surface = surface.merge(gated(crate::assistants::router(assistants), Module::Chat));
        }
        app = app.merge(surface);
    }

    app.layer(middleware::from_fn_with_state(state.clone(), observe))
        .with_state(state)
}

#[derive(Clone)]
pub struct ObserveState {
    metrics: SharedMetrics,
    ready: bool,
}

async fn healthz() -> Response<Body> {
    json_response(StatusCode::OK, &serde_json::json!({"status": "ok"}))
}

async fn readyz(State(state): State<ObserveState>) -> Response<Body> {
    if state.ready {
        json_response(StatusCode::OK, &serde_json::json!({"status": "ready"}))
    } else {
        json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &serde_json::json!({"status": "unavailable"}),
        )
    }
}

async fn metrics(State(state): State<ObserveState>) -> Response<Body> {
    let body = state.metrics.render();
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )
        .body(Body::from(body))
        .expect("valid response")
}

async fn voice_stub() -> Response<Body> {
    json_response(
        StatusCode::NOT_FOUND,
        &serde_json::json!({"error": "voice route not found"}),
    )
}

fn json_response(status: StatusCode, value: &Value) -> Response<Body> {
    let body = serde_json::to_vec(value).expect("serializing a JSON response");
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .expect("valid response")
}

fn text_response(status: StatusCode, body: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(body))
        .expect("valid response")
}

#[derive(Clone)]
struct AppAccess {
    binding: AccessBinding,
    module: Module,
    realm: &'static str,
}

async fn require_app(
    State(auth): State<AppAccess>,
    mut request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let principal = auth
        .binding
        .client
        .authenticate(request.headers().get(header::AUTHORIZATION))
        .await;
    let Some(principal) = principal else {
        tracing::warn!(
            path = %request.uri().path(),
            realm = auth.realm,
            "missing or invalid application bearer token"
        );
        return unauthorized(auth.realm);
    };
    if let Err(forbidden) = principal.require(auth.module) {
        tracing::warn!(
            path = %request.uri().path(),
            token = principal.name.as_str(),
            module = auth.module.id(),
            "application module denied"
        );
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(forbidden.body()))
            .expect("valid response");
    }
    tracing::debug!(
        path = %request.uri().path(),
        token = principal.name.as_str(),
        modules = ?principal.module_ids(),
        "application bearer accepted"
    );
    request.extensions_mut().insert(principal);
    next.run(request).await
}

fn unauthorized(realm: &'static str) -> Response<Body> {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(
            header::WWW_AUTHENTICATE,
            format!("Bearer realm=\"{realm}\""),
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"error":"unauthorized"}"#))
        .expect("valid response")
}

async fn require_bearer(
    State(auth): State<Auth>,
    request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();
    if presented.is_empty() || !constant_time_eq(presented, &auth.token) {
        tracing::warn!(
            path = %request.uri().path(),
            realm = auth.realm,
            "missing or invalid bearer token"
        );
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(
                header::WWW_AUTHENTICATE,
                format!("Bearer realm=\"{}\"", auth.realm),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"error":"unauthorized"}"#))
            .expect("valid response");
    }
    next.run(request).await
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

async fn observe(
    State(state): State<ObserveState>,
    request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let started = Instant::now();
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    let route = route_of(&path);
    state.metrics.observe_http(route, status);
    let duration_ms = started.elapsed().as_millis() as u64;
    match status {
        500.. => log_server_error(response, route, status, duration_ms).await,
        400..500 => {
            tracing::warn!(
                event = "http_request",
                http_path = route,
                http_status = status,
                duration_ms,
                "http request"
            );
            response
        }
        _ => {
            tracing::info!(
                event = "http_request",
                http_path = route,
                http_status = status,
                duration_ms,
                "http request"
            );
            response
        }
    }
}

async fn log_server_error(
    response: Response<Body>,
    route: &str,
    status: u16,
    duration_ms: u64,
) -> Response<Body> {
    if is_event_stream(response.headers()) {
        tracing::warn!(
            event = "http_request",
            http_path = route,
            http_status = status,
            duration_ms,
            "http request"
        );
        return response;
    }
    let (parts, body) = response.into_parts();
    let mut rest = body.into_data_stream();
    let mut read = Vec::new();
    let mut logged = Vec::new();
    while logged.len() < MAX_ERROR_BODY
        && let Some(chunk) = rest.next().await
    {
        logged.extend_from_slice(chunk.as_deref().unwrap_or_default());
        read.push(chunk);
    }
    tracing::warn!(
        event = "http_request",
        http_path = route,
        http_status = status,
        duration_ms,
        reason = error_reason(&logged).as_str(),
        "http request"
    );
    Response::from_parts(parts, Body::from_stream(stream::iter(read).chain(rest)))
}

fn error_reason(body: &[u8]) -> String {
    redact_bearer(&String::from_utf8_lossy(body))
        .chars()
        .take(MAX_ERROR_REASON)
        .collect()
}

fn redact_bearer(text: &str) -> String {
    text.split_inclusive(char::is_whitespace)
        .scan(false, |after_bearer, word| {
            let redacted = if *after_bearer {
                "[redacted] ".to_owned()
            } else {
                word.to_owned()
            };
            *after_bearer = word.trim().eq_ignore_ascii_case("bearer");
            Some(redacted)
        })
        .collect()
}

fn route_of(path: &str) -> &str {
    match path {
        "/mcp" => "/mcp",
        "/v1/voice/utterance" => "/v1/voice/utterance",
        "/v1/voice/result" => "/v1/voice/result",
        "/v1/voice/state" => "/v1/voice/state",
        "/v1/system/summary" => "/v1/system/summary",
        "/v1/system/hosts" => "/v1/system/hosts",
        "/v1/system/k8s" => "/v1/system/k8s",
        "/v1/system/devices" => "/v1/system/devices",
        "/v1/system/hud" => "/v1/system/hud",
        "/v1/assistant/agents" => "/v1/assistant/agents",
        "/v1/assistant/reports" => "/v1/assistant/reports",
        "/v1/assistant/voice" => "/v1/assistant/voice",
        "/v1/assistant/skills" => "/v1/assistant/skills",
        "/v1/assistant/toolsets" => "/v1/assistant/toolsets",
        "/v1/instances" => "/v1/instances",
        "/healthz" => "/healthz",
        "/readyz" => "/readyz",
        "/metrics" => "/metrics",
        _ => prefixed_route(path),
    }
}

fn prefixed_route(path: &str) -> &'static str {
    ROUTE_PREFIXES
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map_or("other", |(_, route)| route)
}

const ROUTE_PREFIXES: [(&str, &str); 3] = [
    ("/v1/chat/", "/v1/chat/*"),
    ("/v1/assistant/", "/v1/assistant/*"),
    ("/v1/voice/", "/v1/voice/*"),
];
const MAX_ERROR_BODY: usize = 4096;
const MAX_ERROR_REASON: usize = 300;

#[derive(Clone)]
struct McpService {
    inner: StreamableHttpService<GatewayHandler, LocalSessionManager>,
}

impl Service<Request<Body>> for McpService {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response<Body>, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let mut inner = self.inner.clone();
        Box::pin(async move {
            let method = request.method().clone();
            let headers = request.headers().clone();

            if method == Method::POST {
                let Some(content_type) = headers
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                else {
                    return Ok(text_response(
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        "Content-Type must be 'application/json'\n",
                    ));
                };
                let essence = content_type
                    .split_once(';')
                    .map_or(content_type, |(value, _)| value)
                    .trim();
                if !essence.eq_ignore_ascii_case("application/json") {
                    return Ok(text_response(
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        "Content-Type must be 'application/json'\n",
                    ));
                }

                let (parts, body) = request.into_parts();
                let Ok(bytes) = axum::body::to_bytes(body, MAX_MCP_BODY).await else {
                    return Ok(text_response(StatusCode::BAD_REQUEST, "Bad Request\n"));
                };
                let has_session = parts.headers.contains_key("mcp-session-id");
                let message: Option<Value> = serde_json::from_slice(&bytes).ok();
                let method_name = message
                    .as_ref()
                    .and_then(|value| value.get("method"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !has_session
                    && !method_name.is_empty()
                    && method_name != "initialize"
                    && let Some(id) = message
                        .as_ref()
                        .and_then(|value| value.get("id"))
                        .filter(|value| !value.is_null())
                {
                    let text = format!(
                        "event: message\ndata: {{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":0,\"message\":{}}}}}\n\n",
                        serde_json::to_string(id).unwrap_or_else(|_| "null".to_owned()),
                        serde_json::to_string(&format!(
                            "method {method_name:?} is invalid during session initialization"
                        ))
                        .unwrap_or_else(|_| "\"\"".to_owned())
                    );
                    return Ok(sse_response(text));
                }

                let mut parts = parts;
                if !parts.headers.contains_key(header::HOST) {
                    parts
                        .headers
                        .insert(header::HOST, "localhost".parse().expect("host"));
                }
                let request = Request::from_parts(parts, Body::from(bytes));
                let response = inner.call(request).await.expect("infallible service");
                let (parts, body) = response.into_parts();
                if is_event_stream(&parts.headers) {
                    let bytes = match body.collect().await {
                        Ok(collected) => collected.to_bytes(),
                        Err(_) => {
                            return Ok(text_response(StatusCode::BAD_GATEWAY, "Bad Gateway\n"));
                        }
                    };
                    let text = String::from_utf8_lossy(&bytes);
                    return Ok(Response::from_parts(
                        parts,
                        Body::from(explicit_event_message(&text)),
                    ));
                }
                return Ok(Response::from_parts(parts, Body::new(body)));
            }

            if method == Method::GET && !headers.contains_key("mcp-session-id") {
                return Ok(text_response(
                    StatusCode::BAD_REQUEST,
                    "Bad Request: GET requires an Mcp-Session-Id header\n",
                ));
            }

            let mut request = request;
            if !request.headers().contains_key(header::HOST) {
                request
                    .headers_mut()
                    .insert(header::HOST, "localhost".parse().expect("host"));
            }
            let response = inner.call(request).await.expect("infallible service");
            if method == Method::DELETE {
                let (mut parts, body) = response.into_parts();
                let _ = body.collect().await;
                parts.status = StatusCode::NO_CONTENT;
                return Ok(Response::from_parts(parts, Body::empty()));
            }
            let (parts, body) = response.into_parts();
            Ok(Response::from_parts(parts, Body::new(body)))
        })
    }
}

fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

fn explicit_event_message(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 16);
    for frame in body.split_inclusive("\n\n") {
        let content = frame.strip_suffix("\n\n").unwrap_or(frame);
        let mut data = String::new();
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
            }
        }
        if data.is_empty() {
            continue;
        }
        out.push_str("event: message\ndata: ");
        out.push_str(&data);
        out.push_str("\n\n");
    }
    if out.is_empty() {
        out.push_str(body);
    }
    out
}

fn sse_response(body: String) -> Response<Body> {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(Body::from(body))
        .expect("valid response")
}

#[allow(dead_code)]
fn _unused(_: &BTreeMap<String, String>) {}

#[allow(dead_code)]
fn _into_response(_: impl IntoResponse) {}

#[cfg(test)]
mod compat_tests {
    use super::explicit_event_message;

    #[test]
    fn drops_the_priming_frame() {
        let body = "\nid: 0\nretry: 3000\n\nevent: message\ndata: {\"a\":1}\n\n";
        assert_eq!(
            explicit_event_message(body),
            "event: message\ndata: {\"a\":1}\n\n"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_paths_are_classified_by_prefix() {
        assert_eq!(route_of("/v1/chat/sessions/s1"), "/v1/chat/*");
        assert_eq!(route_of("/v1/assistant/voice"), "/v1/assistant/voice");
        assert_eq!(route_of("/v1/assistant/agents/a1"), "/v1/assistant/*");
        assert_eq!(route_of("/unknown"), "other");
    }

    #[test]
    fn an_error_reason_hides_bearer_tokens_and_is_bounded() {
        assert_eq!(
            error_reason(b"upstream refused Bearer abc123 here"),
            "upstream refused Bearer [redacted] here"
        );
        assert_eq!(
            error_reason("x".repeat(1000).as_bytes()).len(),
            MAX_ERROR_REASON
        );
    }

    #[tokio::test]
    async fn a_server_error_keeps_its_body_after_logging() {
        let response = Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::from("Wrong number of path arguments"))
            .expect("response");
        let logged = log_server_error(response, "/v1/chat/*", 500, 0).await;
        let body = axum::body::to_bytes(logged.into_body(), 1024)
            .await
            .expect("body");
        assert_eq!(&body[..], b"Wrong number of path arguments");
    }

    #[tokio::test]
    async fn a_long_server_error_is_passed_on_whole() {
        let text = "x".repeat(MAX_ERROR_BODY * 3);
        let response = Response::builder()
            .status(StatusCode::BAD_GATEWAY)
            .header(header::CONTENT_LENGTH, text.len())
            .body(Body::from(text.clone()))
            .expect("response");
        let logged = log_server_error(response, "/v1/chat/*", 502, 0).await;
        assert_eq!(
            logged.headers()[header::CONTENT_LENGTH],
            text.len().to_string()
        );
        let body = axum::body::to_bytes(logged.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(body, text);
    }
}
