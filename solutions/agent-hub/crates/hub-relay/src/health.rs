use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hub_protocol::port::SignalSink;

use crate::metrics::Metrics;
use crate::relay::Relay;
use crate::store::Store;

const METRICS_TYPE: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

pub struct Health<S> {
    pub relay: Arc<Relay<S>>,
    pub store: Arc<Store>,
    pub metrics: Arc<Metrics>,
}

pub fn router<S: SignalSink>(health: Health<S>) -> Router {
    Router::new()
        .route("/healthz", get(home_http::healthz))
        .route("/readyz", get(ready::<S>))
        .route("/metrics", get(metrics::<S>))
        .with_state(Arc::new(health))
}

async fn ready<S: SignalSink>(State(health): State<Arc<Health<S>>>) -> StatusCode {
    if health.relay.is_accepting() && health.store.ping().await.is_ok() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn metrics<S: SignalSink>(State(health): State<Arc<Health<S>>>) -> Response {
    let router = health.relay.router();
    let rendered = health
        .metrics
        .render(router.online(), router.active_streams());
    rendered.map_or_else(
        |_| StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        |text| ([(CONTENT_TYPE, METRICS_TYPE)], text).into_response(),
    )
}
