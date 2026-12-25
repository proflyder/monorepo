use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context as _;
use axum::Router;
use home_runtime::{Supervisor, shutdown_signal};
use home_secret::Token;
use home_telemetry::TelemetryBuilder;
use tokio::net::TcpListener;

use crate::api::{self, PushState};
use crate::config::Config;
use crate::devices::Registry;
use crate::fcm::Sender;
use crate::history::HistoryClient;
use crate::signal_api;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const SHUTDOWN_GRACE: u64 = 5;

pub async fn run() -> anyhow::Result<()> {
    let config = Config::load().context("configuration")?;
    TelemetryBuilder::new()
        .with_json()
        .init()
        .context("telemetry")?;

    let sender = Arc::new(
        Sender::new(
            &config.service_account,
            &config.token_url,
            &config.fcm_url,
            config.timeout,
        )
        .map_err(|error| anyhow::anyhow!("FCM sender: {error}"))?,
    );
    let registry = Arc::new(
        Registry::new(
            &config.scheduler_url,
            config.scheduler_token.clone(),
            config.timeout,
        )
        .map_err(anyhow::Error::msg)?,
    );

    let history = Arc::new(
        HistoryClient::new(
            &config.scheduler_url,
            config.scheduler_token.clone(),
            config.timeout,
        )
        .map_err(anyhow::Error::msg)?,
    );

    let state = PushState {
        sender,
        registry,
        history,
        token: config.token.clone(),
    };
    let agent_signals = config.agent_signal_token.clone();
    if agent_signals.is_none() {
        tracing::warn!("no separate token for agent signals, their route is off");
    }
    let router = service_router(state, agent_signals);

    let listener = TcpListener::bind(&config.listen)
        .await
        .with_context(|| format!("bind {}", config.listen))?;
    tracing::info!(
        service = "phone-push",
        version = VERSION,
        addr = %config.listen,
        "phone-push listening"
    );

    let supervisor = Supervisor::new();
    let cancel = supervisor.token();
    let server = home_http::serve(listener, router, cancel.clone());
    tokio::pin!(server);
    let serve_result = tokio::select! {
        result = &mut server => result,
        () = shutdown_signal() => {
            cancel.cancel();
            server.await
        }
    };
    cancel.cancel();
    let unfinished = supervisor
        .shutdown(std::time::Duration::from_secs(SHUTDOWN_GRACE))
        .await;
    if !unfinished.is_empty() {
        tracing::warn!(?unfinished, "tasks did not stop before the shutdown grace");
    }
    serve_result.context("serve")?;
    tracing::info!(event = "stopped", "phone-push stopped");
    Ok(())
}

pub fn service_router(state: PushState, agent_signals: Option<Token>) -> Router {
    let signals = agent_signals.map_or_else(Router::new, |token| {
        signal_api::router(state.clone(), token)
    });
    api::router(state)
        .merge(crate::health::router())
        .merge(signals)
}

pub async fn healthcheck_exit() -> ExitCode {
    crate::health::run_healthcheck().await
}
