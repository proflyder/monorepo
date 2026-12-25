use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;

use crate::access::Access;
use crate::metrics::Metrics;

#[derive(Clone)]
struct Probe {
    access: Arc<Access>,
    metrics: Arc<Metrics>,
}

pub fn router(access: Arc<Access>, metrics: Arc<Metrics>) -> Router {
    Router::new()
        .route("/healthz", get(home_http::healthz))
        .route("/readyz", get(ready))
        .route("/metrics", get(render))
        .with_state(Probe { access, metrics })
}

async fn ready(State(probe): State<Probe>) -> StatusCode {
    if probe.access.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn render(State(probe): State<Probe>) -> String {
    probe.metrics.render()
}
