use std::process::ExitCode;

use axum::Json;
use axum::Router;
use axum::routing::get;
use serde_json::{Value, json};

use crate::config::Config;

pub fn router() -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/readyz", get(health))
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "service": "phone-push", "version": crate::VERSION}))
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
            let _ = axum::serve(listener, router()).await;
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
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: Value =
            serde_json::from_str(&response.text().await.expect("body")).expect("json");
        assert_eq!(body["service"], "phone-push");
    }
}
