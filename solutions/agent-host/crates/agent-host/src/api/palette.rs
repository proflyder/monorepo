use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use home_chat::model::ErrorKey;

use super::Shared;

pub async fn commands(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(chat) = state.chat.as_ref() else {
        return home_chat::error_response(ErrorKey::ChatSessionNotFound);
    };
    match crate::palette::commands(&state.host, chat, &id) {
        Ok(list) => Json(list).into_response(),
        Err(key) => home_chat::error_response(key),
    }
}

pub async fn header(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    let Some(chat) = state.chat.as_ref() else {
        return home_chat::error_response(ErrorKey::ChatSessionNotFound);
    };
    match crate::palette::header(&state.host, chat, &id) {
        Ok(header) => Json(header).into_response(),
        Err(key) => home_chat::error_response(key),
    }
}
