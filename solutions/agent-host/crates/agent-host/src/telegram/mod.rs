mod client;
pub mod text;

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub use client::{TelegramClient, TelegramError};

use crate::api::failure_text;
use crate::host::{Host, HostError};
use crate::runner::{Event, QuotedMessage, TurnInput};
use crate::store::StoreError;

const SOURCE: &str = "telegram";
const OFFSET_KEY: &str = "telegram.offset";
const RETRY_DELAY: Duration = Duration::from_secs(5);
const TYPING_INTERVAL: Duration = Duration::from_secs(4);

pub const HELP_TEXT: &str = "Send a message to talk to the assistant.\n/new starts a new conversation.\n/cancel stops the current answer.";
pub const BUSY_TEXT: &str = "Still answering the previous message. Send /cancel to stop it.";
pub const VOICE_TEXT: &str = "Voice messages are not supported yet. Please send text.";
pub const UNSUPPORTED_TEXT: &str = "Only text messages are supported for now.";
pub const NEW_TEXT: &str = "Started a new conversation.";
pub const CANCELLED_TEXT: &str = "Cancelling the current answer.";
pub const IDLE_TEXT: &str = "Nothing to cancel.";
pub const EMPTY_TEXT: &str = "(empty reply)";
pub const LOGIN_TEXT: &str = "The assistant is not signed in yet. Run agent-host login in the pod (see the deployment README).";

pub struct BotOptions {
    pub owner: i64,
    pub channel: String,
    pub quote_context: bool,
    pub poll_timeout: Duration,
    pub edit_interval: Duration,
}

pub struct TelegramBot {
    client: Arc<TelegramClient>,
    host: Arc<Host>,
    options: Arc<BotOptions>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    Ignore,
    LeaveChat(i64),
    Reply {
        chat: i64,
        text: &'static str,
    },
    Command {
        chat: i64,
        command: Command,
    },
    Text {
        chat: i64,
        message: i64,
        text: String,
        quoted: Option<QuotedMessage>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    New,
    Cancel,
}

#[must_use]
pub fn classify(update: &Value, owner: i64) -> Inbound {
    let message = &update["message"];
    if !message.is_object() {
        return Inbound::Ignore;
    }
    let chat = message["chat"]["id"].as_i64().unwrap_or_default();
    if message["chat"]["type"].as_str() != Some("private") {
        return Inbound::LeaveChat(chat);
    }
    if message["from"]["id"].as_i64() != Some(owner)
        || chat != owner
        || message["from"]["is_bot"].as_bool() == Some(true)
    {
        return Inbound::Ignore;
    }
    if ["voice", "audio", "video_note"]
        .iter()
        .any(|kind| message.get(*kind).is_some())
    {
        return Inbound::Reply {
            chat,
            text: VOICE_TEXT,
        };
    }
    let Some(text) = message["text"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Inbound::Reply {
            chat,
            text: UNSUPPORTED_TEXT,
        };
    };
    if let Some(command) = text.strip_prefix('/') {
        let name = command.split_whitespace().next().unwrap_or_default();
        let name = name.split('@').next().unwrap_or_default();
        let command = match name {
            "start" | "help" => Some(Command::Help),
            "new" => Some(Command::New),
            "cancel" => Some(Command::Cancel),
            _ => None,
        };
        if let Some(command) = command {
            return Inbound::Command { chat, command };
        }
    }
    let reply = &message["reply_to_message"];
    let quoted = reply["text"]
        .as_str()
        .or_else(|| reply["caption"].as_str())
        .map(|quoted| QuotedMessage {
            author: reply["from"]["username"]
                .as_str()
                .or_else(|| reply["from"]["first_name"].as_str())
                .map(str::to_owned),
            text: quoted.to_owned(),
        });
    Inbound::Text {
        chat,
        message: message["message_id"].as_i64().unwrap_or_default(),
        text: text.to_owned(),
        quoted,
    }
}

fn generation_key(chat: i64) -> String {
    format!("telegram.generation.{chat}")
}

impl TelegramBot {
    #[must_use]
    pub fn new(client: TelegramClient, host: Arc<Host>, options: BotOptions) -> Self {
        Self {
            client: Arc::new(client),
            host,
            options: Arc::new(options),
        }
    }

    fn session(&self, chat: i64) -> Result<String, StoreError> {
        let generation = self
            .host
            .store
            .setting(&generation_key(chat))?
            .unwrap_or_else(|| "0".to_owned());
        Ok(format!("tg_{chat}_{generation}"))
    }

    pub async fn run(self, shutdown: CancellationToken) {
        let mut offset: i64 = self
            .host
            .store
            .setting(OFFSET_KEY)
            .ok()
            .flatten()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        loop {
            let polled = tokio::select! {
                () = shutdown.cancelled() => return,
                polled = self.client.get_updates(offset, self.options.poll_timeout) => polled,
            };
            let updates = match polled {
                Ok(updates) => updates,
                Err(error) => {
                    eprintln!(
                        "{}",
                        json!({ "event": "telegram_poll_failed", "error": error.to_string() })
                    );
                    tokio::select! {
                        () = shutdown.cancelled() => return,
                        () = tokio::time::sleep(RETRY_DELAY) => continue,
                    }
                }
            };
            for update in updates {
                if let Some(id) = update["update_id"].as_i64() {
                    offset = offset.max(id + 1);
                }
                self.handle(classify(&update, self.options.owner)).await;
            }
            let _ = self.host.store.set_setting(OFFSET_KEY, &offset.to_string());
        }
    }

    async fn handle(&self, inbound: Inbound) {
        match inbound {
            Inbound::Ignore => {}
            Inbound::LeaveChat(chat) => {
                let _ = self.client.leave_chat(chat).await;
            }
            Inbound::Reply { chat, text } => {
                let _ = self.client.send_message(chat, text, None).await;
            }
            Inbound::Command { chat, command } => self.command(chat, &command).await,
            Inbound::Text {
                chat,
                message,
                text,
                quoted,
            } => self.start_turn(chat, message, text, quoted).await,
        }
    }

    async fn command(&self, chat: i64, command: &Command) {
        let reply = match command {
            Command::Help => HELP_TEXT,
            Command::New => {
                if let Ok(session) = self.session(chat) {
                    self.host.cancel(&session).await;
                }
                let next = self
                    .host
                    .store
                    .setting(&generation_key(chat))
                    .ok()
                    .flatten()
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0)
                    + 1;
                let _ = self
                    .host
                    .store
                    .set_setting(&generation_key(chat), &next.to_string());
                NEW_TEXT
            }
            Command::Cancel => match self.session(chat) {
                Ok(session) if self.host.cancel(&session).await => CANCELLED_TEXT,
                _ => IDLE_TEXT,
            },
        };
        let _ = self.client.send_message(chat, reply, None).await;
    }

    async fn start_turn(
        &self,
        chat: i64,
        message: i64,
        text: String,
        quoted: Option<QuotedMessage>,
    ) {
        if self.host.login.status() == crate::login::LoginStatus::Required {
            let _ = self
                .client
                .send_message(chat, LOGIN_TEXT, Some(message))
                .await;
            return;
        }
        let Ok(session) = self.session(chat) else {
            return;
        };
        match self.host.store.create(&session, SOURCE, None) {
            Ok(_) | Err(StoreError::Exists(_)) => {}
            Err(_) => return,
        }
        let input = TurnInput {
            text: text.clone(),
            quoted: quoted.filter(|_| self.options.quote_context),
        };
        let events = match self
            .host
            .turn(&session, &self.options.channel, input, &Value::String(text))
            .await
        {
            Ok(events) => events,
            Err(HostError::Busy(_)) => {
                let _ = self
                    .client
                    .send_message(chat, BUSY_TEXT, Some(message))
                    .await;
                return;
            }
            Err(error) => {
                let _ = self
                    .client
                    .send_message(
                        chat,
                        &format!("The agent is unavailable: {error}"),
                        Some(message),
                    )
                    .await;
                return;
            }
        };
        let client = Arc::clone(&self.client);
        let interval = self.options.edit_interval;
        tokio::spawn(stream_reply(client, chat, message, events, interval));
    }
}

struct Reply {
    client: Arc<TelegramClient>,
    chat: i64,
    reply_to: i64,
    sent: Vec<(i64, String)>,
}

impl Reply {
    async fn render(&mut self, text: &str) {
        let parts = text::split(text, text::MESSAGE_LIMIT);
        for (index, part) in parts.iter().enumerate() {
            let part = if part.is_empty() {
                text::PLACEHOLDER
            } else {
                part.as_str()
            };
            if let Some((id, shown)) = self.sent.get_mut(index) {
                if shown != part && self.client.edit_message(self.chat, *id, part).await.is_ok() {
                    part.clone_into(shown);
                }
                continue;
            }
            let reply_to = self.sent.is_empty().then_some(self.reply_to);
            if let Ok(id) = self.client.send_message(self.chat, part, reply_to).await {
                self.sent.push((id, part.to_owned()));
            }
        }
    }
}

async fn stream_reply(
    client: Arc<TelegramClient>,
    chat: i64,
    reply_to: i64,
    mut events: tokio::sync::mpsc::Receiver<Event>,
    interval: Duration,
) {
    let _ = client.send_typing(chat).await;
    let mut reply = Reply {
        client: Arc::clone(&client),
        chat,
        reply_to,
        sent: Vec::new(),
    };
    reply.render(text::PLACEHOLDER).await;
    let mut buffer = String::new();
    let mut last_edit = Instant::now();
    let mut last_typing = Instant::now();
    let final_text = loop {
        let Some(event) = events.recv().await else {
            break if buffer.is_empty() {
                failure_text(crate::runner::FailureKind::Crash, "turn ended")
            } else {
                buffer
            };
        };
        match event {
            Event::TextDelta { text } => {
                buffer.push_str(&text);
                if last_edit.elapsed() >= interval {
                    reply.render(&buffer).await;
                    last_edit = Instant::now();
                }
            }
            Event::Completed { text, .. } => {
                break if text.trim().is_empty() {
                    EMPTY_TEXT.to_owned()
                } else {
                    text
                };
            }
            Event::Failed { kind, message } => {
                let failure = failure_text(kind, &message);
                break if buffer.trim().is_empty() {
                    failure
                } else {
                    format!("{buffer}\n\n{failure}")
                };
            }
            Event::ToolStarted { .. } | Event::ToolCompleted { .. } | Event::ToolDenied { .. } => {
                if last_typing.elapsed() >= TYPING_INTERVAL {
                    let _ = client.send_typing(chat).await;
                    last_typing = Instant::now();
                }
            }
        }
    };
    reply.render(&final_text).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private(from: Value, extra: Value) -> Value {
        let mut message = json!({ "message_id": 3, "chat": { "id": 1, "type": "private" } });
        message["from"] = from;
        if let (Value::Object(target), Value::Object(fields)) = (&mut message, extra) {
            target.extend(fields);
        }
        json!({ "update_id": 1, "message": message })
    }

    #[test]
    fn only_the_owner_in_a_private_chat_is_served() {
        assert_eq!(
            classify(&private(json!({ "id": 2 }), json!({ "text": "x" })), 1),
            Inbound::Ignore
        );
        assert_eq!(
            classify(
                &private(json!({ "id": 1, "is_bot": true }), json!({ "text": "x" })),
                1
            ),
            Inbound::Ignore
        );
        assert_eq!(
            classify(&json!({ "update_id": 1, "edited_message": {} }), 1),
            Inbound::Ignore
        );
        let group = json!({ "update_id": 1, "message": { "chat": { "id": -5, "type": "supergroup" }, "from": { "id": 1 } } });
        assert_eq!(classify(&group, 1), Inbound::LeaveChat(-5));
    }

    #[test]
    fn commands_text_and_media() {
        let command = classify(
            &private(
                json!({ "id": 1 }),
                json!({ "text": "/cancel@agent_bot now" }),
            ),
            1,
        );
        assert_eq!(
            command,
            Inbound::Command {
                chat: 1,
                command: Command::Cancel
            }
        );
        let unknown = classify(
            &private(json!({ "id": 1 }), json!({ "text": "/weather" })),
            1,
        );
        assert!(matches!(unknown, Inbound::Text { ref text, .. } if text == "/weather"));
        let photo = classify(&private(json!({ "id": 1 }), json!({ "photo": [] })), 1);
        assert_eq!(
            photo,
            Inbound::Reply {
                chat: 1,
                text: UNSUPPORTED_TEXT
            }
        );
        let audio = classify(&private(json!({ "id": 1 }), json!({ "audio": {} })), 1);
        assert_eq!(
            audio,
            Inbound::Reply {
                chat: 1,
                text: VOICE_TEXT
            }
        );
    }
}
