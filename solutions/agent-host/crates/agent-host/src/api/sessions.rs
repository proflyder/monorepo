use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Shared, error, sse};
use crate::host::HostError;
use crate::runner::{Event, FailureKind, TurnInput};
use crate::store::{SessionRow, content_text, now};

const SESSION_SOURCE: &str = "api_server";
const MAX_SESSION_ID: usize = 96;
const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct CreateBody {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChatBody {
    message: Value,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SESSION_ID
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn session_json(row: &SessionRow) -> Value {
    json!({
        "id": row.id,
        "source": row.source,
        "title": row.title,
        "started_at": row.started_at,
        "last_active": row.last_active,
        "message_count": row.message_count,
        "preview": row.preview,
    })
}

fn not_found(id: &str) -> Response {
    error(
        StatusCode::NOT_FOUND,
        &format!("Session not found: {id}"),
        "session_not_found",
    )
}

fn storage(failure: &impl std::fmt::Display) -> Response {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        &failure.to_string(),
        "session_store_failed",
    )
}

pub async fn list(State(state): State<Shared>, Query(query): Query<ListQuery>) -> Response {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(0, MAX_LIMIT);
    let offset = query.offset.unwrap_or(0).max(0);
    match state.host.store.list(
        query.source.as_deref().filter(|source| !source.is_empty()),
        limit,
        offset,
    ) {
        Ok(rows) => Json(
            json!({ "object": "list", "data": rows.iter().map(session_json).collect::<Vec<_>>() }),
        )
        .into_response(),
        Err(failure) => storage(&failure),
    }
}

pub async fn create(State(state): State<Shared>, body: Option<Json<CreateBody>>) -> Response {
    let body = body.map(|Json(body)| body).unwrap_or_default();
    let id = body
        .id
        .unwrap_or_else(|| format!("session_{}", Uuid::new_v4().simple()));
    if !valid_id(&id) {
        return error(
            StatusCode::BAD_REQUEST,
            "Invalid session ID",
            "invalid_session_id",
        );
    }
    match state
        .host
        .store
        .create(&id, SESSION_SOURCE, body.title.as_deref())
    {
        Ok(row) => (
            StatusCode::CREATED,
            Json(json!({ "object": "assistant.session", "session": session_json(&row) })),
        )
            .into_response(),
        Err(crate::store::StoreError::Exists(_)) => error(
            StatusCode::CONFLICT,
            &format!("Session already exists: {id}"),
            "session_exists",
        ),
        Err(failure) => storage(&failure),
    }
}

pub async fn read(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.host.store.get(&id) {
        Ok(Some(row)) => {
            Json(json!({ "object": "assistant.session", "session": session_json(&row) }))
                .into_response()
        }
        Ok(None) => not_found(&id),
        Err(failure) => storage(&failure),
    }
}

pub async fn patch(
    State(state): State<Shared>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let title = match body.get("title") {
        None => return read(State(state), Path(id)).await,
        Some(Value::Null) => None,
        Some(Value::String(title)) => {
            Some(title.trim().to_owned()).filter(|title| !title.is_empty())
        }
        Some(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "title must be a string",
                "invalid_title",
            );
        }
    };
    match state.host.store.set_title(&id, title.as_deref()) {
        Ok(Some(row)) => {
            Json(json!({ "object": "assistant.session", "session": session_json(&row) }))
                .into_response()
        }
        Ok(None) => not_found(&id),
        Err(failure) => storage(&failure),
    }
}

pub async fn delete(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    if state.host.is_active(&id) {
        return error(
            StatusCode::CONFLICT,
            "Session has an active turn",
            "session_active_turn",
        );
    }
    match state.host.store.delete(&id) {
        Ok(true) => {
            Json(json!({ "object": "assistant.session.deleted", "id": id, "deleted": true }))
                .into_response()
        }
        Ok(false) => not_found(&id),
        Err(failure) => storage(&failure),
    }
}

pub async fn messages(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.host.store.get(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(&id),
        Err(failure) => return storage(&failure),
    }
    match state.host.store.messages(&id) {
        Ok(rows) => {
            Json(json!({ "object": "list", "session_id": id, "data": rows })).into_response()
        }
        Err(failure) => storage(&failure),
    }
}

struct Frames {
    session: String,
    run: String,
    seq: u64,
}

impl Frames {
    fn next(&mut self, name: &str, mut payload: Value) -> axum::body::Bytes {
        self.seq += 1;
        if let Value::Object(map) = &mut payload {
            map.entry("session_id")
                .or_insert_with(|| Value::String(self.session.clone()));
            map.entry("run_id")
                .or_insert_with(|| Value::String(self.run.clone()));
            map.insert("seq".into(), json!(self.seq));
            map.insert("ts".into(), json!(now()));
        }
        sse::frame(Some(name), &payload)
    }
}

pub async fn chat_stream(
    State(state): State<Shared>,
    Path(id): Path<String>,
    Json(body): Json<ChatBody>,
) -> Response {
    match state.host.store.get(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return not_found(&id),
        Err(failure) => return storage(&failure),
    }
    let text = content_text(&body.message);
    if text.trim().is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "message must contain text",
            "invalid_message",
        );
    }
    let channel = state.api.sessions_channel.clone();
    let mut events = match state
        .host
        .turn(&id, &channel, TurnInput::text(text), &body.message)
        .await
    {
        Ok(events) => events,
        Err(HostError::Busy(_)) => {
            return error(
                StatusCode::CONFLICT,
                "Session has an active turn",
                "session_active_turn",
            );
        }
        Err(failure) => {
            return error(
                StatusCode::BAD_GATEWAY,
                &failure.to_string(),
                "agent_unavailable",
            );
        }
    };
    let (sender, receiver) = sse::channel();
    let message_id = format!("msg_{}", Uuid::new_v4().simple());
    let mut frames = Frames {
        session: id,
        run: format!("run_{}", Uuid::new_v4().simple()),
        seq: 0,
    };
    let user_message = body.message;
    let mirror = state
        .chat
        .clone()
        .filter(|chat| chat.session(&frames.session).is_ok())
        .map(|chat| {
            (
                chat,
                content_text(&user_message),
                format!("api-{}", Uuid::new_v4().simple()),
            )
        });
    tokio::spawn(async move {
        let opening = [
            frames.next(
                "run.started",
                json!({ "user_message": { "role": "user", "content": user_message } }),
            ),
            frames.next(
                "message.started",
                json!({ "message": { "id": message_id, "role": "assistant" } }),
            ),
        ];
        for frame in opening {
            if sender.send(frame).await.is_err() {
                return;
            }
        }
        while let Some(event) = events.recv().await {
            let terminal = event.is_terminal();
            let batch = match event {
                Event::TextDelta { text } => vec![frames.next("assistant.delta", json!({ "message_id": message_id, "delta": text }))],
                Event::ToolStarted { name, .. } => vec![frames.next("tool.started", json!({ "message_id": message_id, "tool_name": name, "preview": null, "args": null }))],
                Event::ToolCompleted { name, ok, .. } => {
                    let kind = if ok { "tool.completed" } else { "tool.failed" };
                    vec![frames.next(kind, json!({ "message_id": message_id, "tool_name": name, "preview": null, "args": null }))]
                }
                Event::ToolDenied { name } => vec![frames.next("tool.failed", json!({ "message_id": message_id, "tool_name": name, "preview": "denied", "args": null }))],
                Event::McpStatus { .. } => Vec::new(),
                Event::Completed { text, usage } => {
                    if let Some((chat, question, client_id)) = &mirror
                        && let Err(key) = chat.record(&frames.session, client_id, question, &text)
                    {
                        eprintln!("{}", json!({ "event": "api_turn_not_mirrored", "session": frames.session, "error": key.as_str() }));
                    }
                    vec![
                    frames.next("assistant.completed", json!({ "message_id": message_id, "content": text })),
                    frames.next("run.completed", json!({ "message_id": message_id, "messages": [], "usage": usage })),
                ]
                }
                Event::Failed { kind: FailureKind::Cancelled, message } => {
                    vec![frames.next("run.cancelled", json!({ "message_id": message_id, "error": message }))]
                }
                Event::Failed { kind, message } => vec![frames.next(
                    "run.failed",
                    json!({ "message_id": message_id, "error": super::completions::failure_text(kind, &message), "kind": kind }),
                )],
            };
            for frame in batch {
                if sender.send(frame).await.is_err() {
                    return;
                }
            }
            if terminal {
                break;
            }
        }
        let done = frames.next("done", json!({}));
        let _ = sender.send(done).await;
    });
    sse::response(receiver)
}
