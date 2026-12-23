use std::process::ExitCode;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

use crate::api::GatewayState;
use crate::config::Config;

pub fn liveness_router() -> Router {
    Router::new().route("/healthz", get(|| std::future::ready(health())))
}

pub fn router(state: GatewayState) -> Router {
    liveness_router().merge(Router::new().route("/readyz", get(ready)).with_state(state))
}

fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "secrets-gateway",
        "version": crate::VERSION
    }))
}

async fn ready(State(state): State<GatewayState>) -> Response {
    if !state.access.cache().is_fresh() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"status": "not_ready", "reason": "access_snapshot"})),
        )
            .into_response();
    }
    match state.openbao.health().await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({
                "status": "ready",
                "service": "secrets-gateway",
                "version": crate::VERSION
            })),
        )
            .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"status": "not_ready", "reason": "openbao"})),
        )
            .into_response(),
    }
}

pub async fn run_healthcheck() -> ExitCode {
    home_probe::exit_code(check().await)
}

async fn check() -> Result<(), String> {
    let config = Config::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.listen)?;
    home_probe::probe(&format!("{url}/healthz"), home_probe::TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn healthz_answers_without_a_token() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, liveness_router()).await;
        });
        let client = home_tls::public_https_client()
            .expect("client builder")
            .build()
            .expect("client");
        let response = client
            .get(format!("http://{address}/healthz"))
            .send()
            .await
            .expect("healthz");
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_str(&response.text().await.expect("body")).expect("json");
        assert_eq!(body["service"], "secrets-gateway");
    }
}
