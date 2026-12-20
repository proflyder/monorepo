use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Shared, error, sse};
use crate::host::HostError;
use crate::runner::{Event, FailureKind, TurnInput, Usage};
use crate::store::content_text;

const COMPLETION_SOURCE: &str = "api_server";
const PREFIX_NAMESPACE: Uuid = Uuid::from_u128(0x2b7d_51c0_8e4f_4a3b_9d61_07c2_e5a8_f314);

#[derive(Debug, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default)]
    pub content: Value,
}

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    #[serde(default)]
    pub model: Option<String>,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub stream: bool,
}

fn prefix_key(messages: &[(String, String)]) -> String {
    let encoded = serde_json::to_string(messages).unwrap_or_default();
    Uuid::new_v5(&PREFIX_NAMESPACE, encoded.as_bytes()).to_string()
}

fn transcript(prior: &[(String, String)], last: &str) -> String {
    let mut parts = Vec::new();
    let system: Vec<&str> = prior
        .iter()
        .filter(|(role, _)| role == "system")
        .map(|(_, text)| text.as_str())
        .collect();
    if !system.is_empty() {
        parts.push(format!("Caller instructions:\n{}", system.join("\n\n")));
    }
    let history: Vec<String> = prior
        .iter()
        .filter(|(role, text)| role != "system" && !text.is_empty())
        .map(|(role, text)| format!("{role}: {text}"))
        .collect();
    if !history.is_empty() {
        parts.push(format!("Earlier conversation:\n{}", history.join("\n")));
    }
    parts.push(last.to_owned());
    parts.join("\n\n")
}

#[must_use]
pub fn failure_text(kind: FailureKind, message: &str) -> String {
    match kind {
        FailureKind::RateLimited => "The agent usage limit is reached; try again later.".to_owned(),
        FailureKind::Auth => {
            "The agent is not signed in; the owner has to run agent-host login in the pod."
                .to_owned()
        }
        FailureKind::Timeout => "The agent did not answer in time.".to_owned(),
        FailureKind::Cancelled => "The request was cancelled.".to_owned(),
        FailureKind::Agent | FailureKind::Crash | FailureKind::Protocol => {
            format!(
                "The agent failed: {}",
                message.lines().next().unwrap_or_default()
            )
        }
    }
}

pub(super) fn chunk(
    id: &str,
    created: i64,
    model: &str,
    delta: &Value,
    finish: Option<&str>,
) -> Value {
    json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": created,
        "model": model,
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }],
    })
}

fn usage_json(usage: Option<&Usage>) -> Value {
    usage.map_or(Value::Null, |usage| {
        json!({
            "prompt_tokens": usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens,
            "completion_tokens": usage.output_tokens,
            "total_tokens": usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens + usage.output_tokens,
        })
    })
}

pub async fn chat_completions(
    State(state): State<Shared>,
    headers: HeaderMap,
    Json(request): Json<ChatRequest>,
) -> Response {
    let messages: Vec<(String, String)> = request
        .messages
        .iter()
        .map(|message| (message.role.clone(), content_text(&message.content)))
        .collect();
    let Some((last_role, last_text)) = messages.last().cloned() else {
        return error(
            StatusCode::BAD_REQUEST,
            "messages must not be empty",
            "invalid_messages",
        );
    };
    if last_role != "user" || last_text.trim().is_empty() {
        return error(
            StatusCode::BAD_REQUEST,
            "the last message must be a non-empty user message",
            "invalid_messages",
        );
    }
    if let Some(chat) = speaker_chat(&state, &headers) {
        let completion = super::speaker::Completion {
            id: format!("chatcmpl-{}", Uuid::new_v4().simple()),
            created: crate::store::now() as i64,
            model: request.model.unwrap_or_else(|| state.api.model_id.clone()),
        };
        return super::speaker::speak(chat, completion, last_text, request.stream).await;
    }
    let probing = headers.contains_key(super::speaker::PROBE_HEADER);
    let prior = &messages[..messages.len() - 1];
    let store = &state.host.store;
    let continued = if prior.is_empty() || probing {
        None
    } else {
        store.find_by_prefix(&prefix_key(prior)).ok().flatten()
    };
    let (session, input) = if let Some(session) = continued {
        (session, last_text.clone())
    } else {
        let session = format!("chat_{}", Uuid::new_v4().simple());
        if let Err(failure) = store.create(&session, COMPLETION_SOURCE, None) {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &failure.to_string(),
                "session_store_failed",
            );
        }
        (session, transcript(prior, &last_text))
    };
    let probe = probing.then(|| ProbeSession {
        store: std::sync::Arc::clone(store),
        session: session.clone(),
    });
    let user_content = request
        .messages
        .last()
        .map(|message| message.content.clone())
        .unwrap_or_default();
    let channel = state.api.completions_channel.clone();
    let mut events = match state
        .host
        .turn(&session, &channel, TurnInput::text(input), &user_content)
        .await
    {
        Ok(events) => events,
        Err(HostError::Busy(_)) => {
            return error(
                StatusCode::CONFLICT,
                "conversation already has an active turn",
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
    let model = request.model.unwrap_or_else(|| state.api.model_id.clone());
    let id = format!("chatcmpl-{}", Uuid::new_v4().simple());
    let created = crate::store::now() as i64;
    let mut remember = {
        let state = state.clone();
        let session = session.clone();
        let mut history = messages.clone();
        move |reply: &str| {
            if probing {
                return;
            }
            history.push(("assistant".to_owned(), reply.to_owned()));
            let _ = state.host.store.set_prefix(&session, &prefix_key(&history));
        }
    };
    if !request.stream {
        let mut text = String::new();
        let mut usage = None;
        let mut failure = None;
        while let Some(event) = events.recv().await {
            match event {
                Event::Completed {
                    text: final_text,
                    usage: final_usage,
                } => {
                    text = final_text;
                    usage = final_usage;
                    remember(&text);
                    break;
                }
                Event::Failed { kind, message } => {
                    text = failure_text(kind, &message);
                    failure = Some(kind);
                    break;
                }
                _ => {}
            }
        }
        let mut body = json!({
            "id": id,
            "object": "chat.completion",
            "created": created,
            "model": model,
            "choices": [{ "index": 0, "message": { "role": "assistant", "content": text }, "finish_reason": "stop" }],
            "usage": usage_json(usage.as_ref()),
        });
        if let Some(kind) = failure {
            body["agent_failure"] = json!({ "kind": kind });
        }
        drop(probe);
        return Json(body).into_response();
    }
    let (frames, receiver) = sse::channel();
    tokio::spawn(async move {
        let _probe = probe;
        let send = |value: Value| sse::frame(None, &value);
        if frames
            .send(send(chunk(
                &id,
                created,
                &model,
                &json!({ "role": "assistant" }),
                None,
            )))
            .await
            .is_err()
        {
            return;
        }
        while let Some(event) = events.recv().await {
            let content = match event {
                Event::Completed { text, .. } => {
                    remember(&text);
                    text
                }
                Event::Failed { kind, message } => failure_text(kind, &message),
                _ => continue,
            };
            if !content.is_empty()
                && frames
                    .send(send(chunk(
                        &id,
                        created,
                        &model,
                        &json!({ "content": content }),
                        None,
                    )))
                    .await
                    .is_err()
            {
                return;
            }
            break;
        }
        let _ = frames
            .send(send(chunk(&id, created, &model, &json!({}), Some("stop"))))
            .await;
        let _ = frames.send(sse::done()).await;
    });
    sse::response(receiver)
}

struct ProbeSession {
    store: std::sync::Arc<crate::store::Store>,
    session: String,
}

impl Drop for ProbeSession {
    fn drop(&mut self) {
        let _ = self.store.delete(&self.session);
    }
}

fn speaker_chat(state: &Shared, headers: &HeaderMap) -> Option<std::sync::Arc<home_chat::Chat>> {
    let probe = headers.contains_key(super::speaker::PROBE_HEADER);
    state
        .chat
        .clone()
        .filter(|chat| !probe && chat.speaker().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_depends_on_every_message() {
        let a = vec![("user".to_owned(), "hi".to_owned())];
        let b = vec![
            ("user".to_owned(), "hi".to_owned()),
            ("assistant".to_owned(), "yo".to_owned()),
        ];
        assert_eq!(prefix_key(&a), prefix_key(&a.clone()));
        assert_ne!(prefix_key(&a), prefix_key(&b));
    }

    #[test]
    fn transcript_carries_system_and_history() {
        let prior = vec![
            ("system".to_owned(), "be short".to_owned()),
            ("user".to_owned(), "a".to_owned()),
            ("assistant".to_owned(), "b".to_owned()),
        ];
        assert_eq!(
            transcript(&prior, "c"),
            "Caller instructions:\nbe short\n\nEarlier conversation:\nuser: a\nassistant: b\n\nc"
        );
        assert_eq!(transcript(&[], "c"), "c");
    }
}
