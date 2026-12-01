use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use super::{Shared, error};
use crate::watch::{RunError, Watches};

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct RunQuery {
    wait: bool,
}

fn no_watches() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "No watches are configured",
        "watch_not_found",
    )
}

fn watches(state: &Shared) -> Option<Arc<Watches>> {
    state.host.watches.get().cloned()
}

pub async fn list(State(state): State<Shared>) -> Response {
    watches(&state).map_or_else(no_watches, |watches| {
        axum::Json(json!({ "object": "list", "data": watches.statuses() })).into_response()
    })
}

fn run_error(id: &str, failure: RunError) -> Response {
    match failure {
        RunError::Unknown => error(
            StatusCode::NOT_FOUND,
            &format!("Unknown watch {id}"),
            "watch_not_found",
        ),
        RunError::Busy => (
            StatusCode::CONFLICT,
            axum::Json(json!({ "id": id, "status": "busy" })),
        )
            .into_response(),
    }
}

pub async fn run(
    State(state): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<RunQuery>,
) -> Response {
    let Some(watches) = watches(&state) else {
        return no_watches();
    };
    if query.wait {
        return match watches.run_now(&id).await {
            Ok(outcome) => {
                axum::Json(json!({ "id": id, "status": "completed", "outcome": outcome }))
                    .into_response()
            }
            Err(failure) => run_error(&id, failure),
        };
    }
    match watches.start_run(&id, watches.post_summary(&id)) {
        Ok(()) => (
            StatusCode::ACCEPTED,
            axum::Json(json!({ "id": id, "status": "started" })),
        )
            .into_response(),
        Err(failure) => run_error(&id, failure),
    }
}

pub async fn run_session(State(state): State<Shared>, Path(session): Path<String>) -> Response {
    let Some(watches) = watches(&state) else {
        return no_watches();
    };
    let Some(owner) = watches.owner_of(&session) else {
        return error(
            StatusCode::NOT_FOUND,
            &format!("No watch owns session {session}"),
            "watch_not_found",
        );
    };
    match watches.start_run(&owner.id, watches.post_summary(&owner.id)) {
        Ok(()) => (
            StatusCode::ACCEPTED,
            axum::Json(json!({ "id": owner.id, "status": "started" })),
        )
            .into_response(),
        Err(failure) => run_error(&owner.id, failure),
    }
}

pub async fn mcp(
    State(state): State<Shared>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    crate::watch::mcp::handle(state.host.watches.get().cloned(), &headers, &body)
}
