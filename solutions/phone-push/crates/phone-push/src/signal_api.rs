use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use home_app_auth::Module;
use home_secret::Token;
use serde::Serialize;

use crate::agent_signal::AgentSignal;
use crate::api::{PushState, error, fan_out, now, registry_unavailable};
use crate::fcm::Message;
use crate::signal_gate::{Admission, Claim, Gate};

pub const PATH: &str = "/v1/push/agent-signal";
pub const MAX_BODY_BYTES: usize = 512;
pub const AUDIENCE: Module = Module::System;

#[derive(Clone)]
struct SignalState {
    push: PushState,
    gate: Arc<Gate>,
}

#[derive(Debug, Serialize)]
struct Accepted {
    result: &'static str,
}

pub fn router(push: PushState, token: Token) -> Router {
    let state = SignalState {
        push,
        gate: Arc::new(Gate::default()),
    };
    let router = Router::new().route(PATH, post(receive)).with_state(state);
    home_http::with_bearer(home_http::with_body_limit(router, MAX_BODY_BYTES), token)
}

async fn receive(State(state): State<SignalState>, body: Bytes) -> Response {
    let Ok(signal) = AgentSignal::parse(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid signal");
    };
    match state.gate.admit(&signal) {
        Admission::Deliver(claim) => tokio::spawn(deliver(state.push, signal, claim))
            .await
            .unwrap_or_else(|failure| {
                tracing::error!(error = %failure, "agent signal delivery failed");
                error(StatusCode::INTERNAL_SERVER_ERROR, "delivery failed")
            }),
        Admission::Duplicate => accepted("duplicate"),
        Admission::InProgress => error(StatusCode::CONFLICT, "delivery in progress"),
        Admission::Limited { retry_after } => {
            let seconds = retry_after.as_secs().max(1).to_string();
            let answer = error(StatusCode::TOO_MANY_REQUESTS, "too many signals");
            ([(header::RETRY_AFTER, seconds)], answer).into_response()
        }
    }
}

async fn deliver(push: PushState, signal: AgentSignal, claim: Claim) -> Response {
    let devices = match push.registry.list_for(Some(AUDIENCE.id())).await {
        Ok(devices) => devices,
        Err(failure) => return registry_unavailable(&failure),
    };
    let delivery = fan_out(push, Message::AgentSignal(signal), devices, now()).await;
    if delivery.sent == 0 {
        return error(StatusCode::BAD_GATEWAY, "no phone was reached");
    }
    claim.delivered();
    accepted("delivered")
}

fn accepted(result: &'static str) -> Response {
    Json(Accepted { result }).into_response()
}
