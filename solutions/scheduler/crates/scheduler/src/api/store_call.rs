use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use home_sqlite::SqliteError;
use serde::Serialize;

use crate::domain::ErrorKind;
use crate::store::{Store, StoreError};

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

pub async fn store_call<T, F>(store: Arc<Store>, call: F) -> Result<T, StoreError>
where
    T: Send + 'static,
    F: FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || call(&store))
        .await
        .unwrap_or(Err(StoreError::Sqlite(SqliteError::Panicked)))
}

pub async fn blocking<T, F>(store: Arc<Store>, call: F) -> Result<T, Box<Response>>
where
    T: Send + 'static,
    F: FnOnce(&Store) -> Result<T, StoreError> + Send + 'static,
{
    store_call(store, call)
        .await
        .map_err(|failure| Box::new(store_error(&failure)))
}

pub fn store_error(failure: &StoreError) -> Response {
    match failure.kind() {
        Some(ErrorKind::InvalidArgument) => error(StatusCode::BAD_REQUEST, "invalid argument"),
        Some(ErrorKind::LimitExceeded) => error(StatusCode::TOO_MANY_REQUESTS, "limit exceeded"),
        Some(ErrorKind::NotFound) => error(StatusCode::NOT_FOUND, "not found"),
        Some(ErrorKind::Precondition) => error(StatusCode::CONFLICT, "conflict"),
        _ => error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"),
    }
}

pub fn error(status: StatusCode, message: &'static str) -> Response {
    (status, Json(ErrorResponse { error: message })).into_response()
}
