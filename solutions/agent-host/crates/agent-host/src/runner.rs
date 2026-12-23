use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const SESSION_NAMESPACE: Uuid = Uuid::from_u128(0x5f0c_8a2e_93d4_4b61_a7e2_1c9d_40b3_6e85);
const TURN_EVENT_BUFFER: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionId(String);

impl SessionId {
    #[must_use]
    pub fn derive(instance: &str, conversation: &str, generation: u32) -> Self {
        let key = format!("{instance}\n{conversation}\n{generation}");
        Self(Uuid::new_v5(&SESSION_NAMESPACE, key.as_bytes()).to_string())
    }

    #[must_use]
    pub fn fresh() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub resume: bool,
    pub streaming: bool,
    pub warm_process: bool,
    pub mcp: bool,
    pub tool_allowlist: bool,
    pub cancel: bool,
    pub caller_session_id: bool,
    pub commands: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunnerCommand {
    pub name: String,
    pub description: String,
}

#[must_use]
pub fn channel_commands(
    config: &crate::config::InstanceConfig,
    catalog: &[(&str, &str)],
) -> std::collections::BTreeMap<String, Vec<RunnerCommand>> {
    config
        .channels
        .iter()
        .map(|(name, channel)| {
            let allowed = catalog
                .iter()
                .filter(|(command, _)| channel.allows_command(command))
                .map(|(command, description)| RunnerCommand {
                    name: (*command).to_owned(),
                    description: (*description).to_owned(),
                })
                .collect();
            (name.clone(), allowed)
        })
        .collect()
}

pub async fn command_as_turn(
    runner: &dyn Runner,
    id: SessionId,
    name: &str,
    args: &str,
) -> Result<String, RunnerError> {
    let line = format!("/{name} {args}").trim_end().to_owned();
    let mut stream = runner.turn(id, TurnInput::text(line)).await?;
    while let Some(event) = stream.next().await {
        match event {
            Event::Completed { text, .. } if text.trim().is_empty() => {
                return Ok(format!("/{name}: {COMMAND_DONE_TEXT}"));
            }
            Event::Completed { text, .. } => return Ok(text),
            Event::Failed { message, .. } => return Err(RunnerError::Command(message)),
            _ => {}
        }
    }
    Err(RunnerError::Command(format!("/{name}: no result")))
}

pub const COMMAND_DONE_TEXT: &str = "выполнено";
pub const COMPACT_COMMAND: &str = "compact";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    pub conversation: String,
    pub channel: String,
    pub id: SessionId,
}

impl SessionSpec {
    #[must_use]
    pub fn new(conversation: impl Into<String>, channel: impl Into<String>) -> Self {
        Self {
            conversation: conversation.into(),
            channel: channel.into(),
            id: SessionId::fresh(),
        }
    }

    #[must_use]
    pub fn with_id(mut self, id: SessionId) -> Self {
        self.id = id;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHandle {
    pub id: SessionId,
    pub channel: String,
    pub established: bool,
    pub native_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuotedMessage {
    pub author: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnInput {
    pub text: String,
    pub quoted: Option<QuotedMessage>,
    pub channel: Option<String>,
}

impl TurnInput {
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            quoted: None,
            channel: None,
        }
    }

    #[must_use]
    pub fn render(&self) -> String {
        let Some(quoted) = &self.quoted else {
            return self.text.clone();
        };
        let author = quoted.author.as_deref().unwrap_or("unknown");
        let body = quoted
            .text
            .lines()
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Replying to a message from {author}:\n{body}\n\n{}",
            self.text
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: Option<f64>,
    pub duration_ms: Option<u64>,
    pub context_window: Option<std::num::NonZeroU64>,
    pub model: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<std::num::NonZeroU64>,
}

impl Usage {
    #[must_use]
    pub fn context_tokens(&self) -> u64 {
        self.context.map_or(
            self.input_tokens + self.cache_read_tokens + self.cache_write_tokens,
            std::num::NonZeroU64::get,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    RateLimited,
    Auth,
    Agent,
    Crash,
    Timeout,
    Cancelled,
    Protocol,
}

impl FailureKind {
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::RateLimited => "Лимит ассистента исчерпан, попробуйте позже.",
            Self::Auth => "Ассистенту нужен вход в аккаунт.",
            Self::Timeout => "Ассистент не ответил вовремя.",
            Self::Cancelled => "Запрос отменён.",
            Self::Agent | Self::Crash | Self::Protocol => "Ассистент не смог ответить.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAuth {
    Connected,
    NeedsAuth,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    TextDelta { text: String },
    ToolStarted { id: String, name: String },
    ToolCompleted { id: String, name: String, ok: bool },
    ToolDenied { name: String },
    McpStatus { server: String, status: McpAuth },
    ToolsReported { tools: Vec<String> },
    Completed { text: String, usage: Option<Usage> },
    Failed { kind: FailureKind, message: String },
}

impl Event {
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed { .. } | Self::Failed { .. })
    }

    #[must_use]
    pub fn failed(kind: FailureKind, message: impl Into<String>) -> Self {
        Self::Failed {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RunnerError {
    #[error("unknown session {0}")]
    UnknownSession(SessionId),
    #[error("session {0} already exists")]
    SessionExists(SessionId),
    #[error("session {0} already has an active turn")]
    Busy(SessionId),
    #[error("unknown channel {0}")]
    UnknownChannel(String),
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("unknown command {0}")]
    UnknownCommand(String),
    #[error("command failed: {0}")]
    Command(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

pub type TurnSender = mpsc::Sender<Event>;

pub struct TurnStream {
    receiver: mpsc::Receiver<Event>,
}

impl TurnStream {
    #[must_use]
    pub fn channel() -> (TurnSender, Self) {
        let (sender, receiver) = mpsc::channel(TURN_EVENT_BUFFER);
        (sender, Self { receiver })
    }

    pub async fn next(&mut self) -> Option<Event> {
        self.receiver.recv().await
    }

    pub async fn collect(mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(event) = self.receiver.recv().await {
            let terminal = event.is_terminal();
            events.push(event);
            if terminal {
                break;
            }
        }
        events
    }
}

impl futures::Stream for TurnStream {
    type Item = Event;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Event>> {
        self.receiver.poll_recv(context)
    }
}

pub trait Runner: Send + Sync {
    fn kind(&self) -> &'static str;

    fn capabilities(&self) -> Capabilities;

    fn start(&self, spec: SessionSpec) -> BoxFuture<'_, Result<SessionHandle, RunnerError>>;

    fn resume(&self, handle: SessionHandle) -> BoxFuture<'_, Result<SessionHandle, RunnerError>>;

    fn session(&self, id: &SessionId) -> Option<SessionHandle>;

    fn turn(
        &self,
        id: SessionId,
        input: TurnInput,
    ) -> BoxFuture<'_, Result<TurnStream, RunnerError>>;

    fn cancel(&self, id: SessionId) -> BoxFuture<'_, Result<bool, RunnerError>>;

    fn commands(&self, _channel: &str) -> Vec<RunnerCommand> {
        Vec::new()
    }

    fn command(
        &self,
        _id: SessionId,
        name: String,
        _args: String,
    ) -> BoxFuture<'_, Result<String, RunnerError>> {
        Box::pin(async move { Err(RunnerError::UnknownCommand(name)) })
    }

    fn prompt_fingerprint(&self, _channel: &str) -> Option<String> {
        None
    }

    fn compact(&self, id: SessionId) -> BoxFuture<'_, Result<(), RunnerError>> {
        Box::pin(async move {
            let _ = id;
            Err(RunnerError::UnknownCommand(COMPACT_COMMAND.to_owned()))
        })
    }

    fn forget(&self, id: SessionId) -> BoxFuture<'_, ()>;

    fn shutdown(&self) -> BoxFuture<'_, ()>;

    fn recycle(&self) -> BoxFuture<'_, usize> {
        Box::pin(async { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_id_is_deterministic_per_instance_conversation_and_generation() {
        let first = SessionId::derive("work", "chat-1", 0);
        assert_eq!(first, SessionId::derive("work", "chat-1", 0));
        assert_ne!(first, SessionId::derive("home", "chat-1", 0));
        assert_ne!(first, SessionId::derive("work", "chat-2", 0));
        assert_ne!(first, SessionId::derive("work", "chat-1", 1));
        assert!(Uuid::parse_str(first.as_str()).is_ok());
    }

    #[test]
    fn fresh_session_specs_never_share_an_id() {
        let first = SessionSpec::new("watch-run-0", "chat");
        let second = SessionSpec::new("watch-run-0", "chat");
        assert_ne!(first.id, second.id);
        assert_eq!(
            Uuid::parse_str(first.id.as_str())
                .unwrap()
                .get_version_num(),
            4
        );
    }

    #[test]
    fn quoted_message_is_rendered_before_the_question() {
        let input = TurnInput {
            text: "what broke?".into(),
            quoted: Some(QuotedMessage {
                author: Some("alerts".into()),
                text: "FIRING disk full\nhost: nas".into(),
            }),
            channel: None,
        };
        assert_eq!(
            input.render(),
            "Replying to a message from alerts:\n> FIRING disk full\n> host: nas\n\nwhat broke?"
        );
    }
}
