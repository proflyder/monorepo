use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use home_chat::Chat;
use home_chat::model::{ErrorKey, Message, SendRequest, Status};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::completions::chunk;
use super::{error, sse};
use crate::conversations::SPEAKER_SESSION;

pub const PROBE_HEADER: &str = "x-agent-host-probe";

enum Spoken {
    Delta(String),
    Final(String),
}

pub struct Completion {
    pub id: String,
    pub created: i64,
    pub model: String,
}

pub async fn speak(
    chat: Arc<Chat>,
    completion: Completion,
    text: String,
    stream: bool,
) -> Response {
    let events = chat.subscribe();
    let request = SendRequest {
        client_id: format!("voice-{}", Uuid::new_v4().simple()),
        session_id: Some(SPEAKER_SESSION.to_owned()),
        text,
        reply_to: None,
        attachments: Vec::new(),
    };
    let reply_id = match chat.send(&request) {
        Ok(sent) => sent.reply.id,
        Err(key) => return error(StatusCode::BAD_REQUEST, key.as_str(), "chat_rejected"),
    };
    let (updates, received) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let deltas = updates.clone();
        let reply = chat
            .follow(events, &reply_id, |delta| {
                let _sent = deltas.send(Spoken::Delta(delta.to_owned()));
            })
            .await;
        let _sent = updates.send(Spoken::Final(spoken_text(reply)));
    });
    if stream {
        return streamed(completion, received);
    }
    whole(completion, received).await
}

async fn whole(completion: Completion, mut received: mpsc::UnboundedReceiver<Spoken>) -> Response {
    let mut text = String::new();
    while let Some(update) = received.recv().await {
        if let Spoken::Final(final_text) = update {
            text = final_text;
        }
    }
    Json(json!({
        "id": completion.id,
        "object": "chat.completion",
        "created": completion.created,
        "model": completion.model,
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": text }, "finish_reason": "stop" }],
        "usage": Value::Null,
    }))
    .into_response()
}

fn streamed(completion: Completion, mut received: mpsc::UnboundedReceiver<Spoken>) -> Response {
    let (frames, receiver) = sse::channel();
    tokio::spawn(async move {
        let frame = |delta: &Value, finish: Option<&str>| {
            sse::frame(
                None,
                &chunk(
                    &completion.id,
                    completion.created,
                    &completion.model,
                    delta,
                    finish,
                ),
            )
        };
        if frames
            .send(frame(&json!({ "role": "assistant" }), None))
            .await
            .is_err()
        {
            return;
        }
        let mut streamed = String::new();
        while let Some(update) = received.recv().await {
            let content = match update {
                Spoken::Delta(delta) => {
                    streamed.push_str(&delta);
                    delta
                }
                Spoken::Final(text) => text
                    .strip_prefix(streamed.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            };
            if !content.is_empty()
                && frames
                    .send(frame(&json!({ "content": content }), None))
                    .await
                    .is_err()
            {
                return;
            }
        }
        let _ = frames.send(frame(&json!({}), Some("stop"))).await;
        let _ = frames.send(sse::done()).await;
    });
    sse::response(receiver)
}

fn spoken_text(reply: Result<Message, ErrorKey>) -> String {
    match reply {
        Ok(message) if message.status == Status::Done => crate::markup::to_plain(&message.text),
        Ok(message) => failure_text(message.error.unwrap_or(ErrorKey::ChatUpstreamFailed)),
        Err(key) => failure_text(key),
    }
}

#[must_use]
pub fn failure_text(key: ErrorKey) -> String {
    match key {
        ErrorKey::ChatStopped => "The request was cancelled.".to_owned(),
        ErrorKey::ChatUpstreamUnavailable => "The agent did not answer in time.".to_owned(),
        other => format!("The agent failed: {}", other.as_str()),
    }
}
