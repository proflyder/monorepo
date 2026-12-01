use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use home_chat::cards::{ActionRequest, MAX_ACTION_TEXT_CHARS};
use home_chat::model::ErrorKey;

use super::Shared;
use crate::cards::{Actions, Target};
use crate::watch::Pressed;

fn request_of(body: &[u8]) -> Result<ActionRequest, ErrorKey> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(ActionRequest::default());
    }
    let request: ActionRequest =
        serde_json::from_slice(body).map_err(|_| ErrorKey::ChatTextEmpty)?;
    match request.text.as_deref().map(str::trim) {
        Some(text) if text.chars().count() > MAX_ACTION_TEXT_CHARS => {
            Err(ErrorKey::ChatTextTooLong)
        }
        Some("") => Err(ErrorKey::ChatTextEmpty),
        _ => Ok(request),
    }
}

pub async fn press(
    State(state): State<Shared>,
    Path((id, action)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(chat) = state.chat.clone() else {
        return home_chat::error_response(ErrorKey::ChatNotFound);
    };
    if headers.contains_key(home_chat::ALERTS_HIDDEN_HEADER)
        && chat
            .message(&id)
            .is_ok_and(|message| message.alert.is_some())
    {
        return home_chat::error_response(ErrorKey::ChatNotFound);
    }
    let request = match request_of(&body) {
        Ok(request) => request,
        Err(key) => return home_chat::error_response(key),
    };
    let actions = Actions::new(std::sync::Arc::clone(&state.host), chat);
    let pressing = match actions
        .press(Target::Message(&id), &action, request.text.as_deref())
        .await
    {
        Ok(pressing) => pressing,
        Err(key) => return home_chat::error_response(key),
    };
    if let Some(Pressed::Turn(turn)) = &pressing.pressed {
        match actions.start_turn(turn) {
            Ok(reply) if action == crate::watch::SEND_ACTION => {
                actions.follow_send(pressing.key, reply.id);
            }
            Ok(_) => {}
            Err(key) => return home_chat::error_response(key),
        }
    }
    pressing.message.map_or_else(
        || home_chat::error_response(ErrorKey::ChatCardNotFound),
        |message| Json(message).into_response(),
    )
}
