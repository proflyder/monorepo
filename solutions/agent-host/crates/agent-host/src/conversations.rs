use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use home_chat::model::{ErrorKey, Message, Role, Status};
use home_chat::store::{Scope, Store as ChatStore};
use home_chat::turn::{BoxFuture, Turn, TurnApi, TurnEvent};
use home_chat::{Chat, SystemSession};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::InstanceConfig;
use crate::host::Host;
use crate::runner::{Event, FailureKind, TurnInput};
use crate::store::{QueuedTurn, StoreError};

pub const SPEAKER_SESSION: &str = "speaker";
pub const ALERTS_SESSION: &str = "home-app";
const DEFAULT_SESSION: &str = "main";
const APP_SOURCE: &str = "app";
const RECAP_CHARS: usize = 300;
const RUN_COMMAND: &str = "/run";

pub fn run_command(watches: &Arc<crate::watch::Watches>, text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    if words.next()? != RUN_COMMAND {
        return None;
    }
    let id = words.next();
    Some(watches.run_command(id, watches.post_text_summary(id.unwrap_or_default())))
}

pub fn sync_command(host: &Host, text: &str) -> Option<String> {
    if text.trim() != crate::tracks::SYNC_COMMAND {
        return None;
    }
    let Some(tracks) = host.tracks.get().cloned() else {
        return Some(crate::tracks::text::NONE_TEXT.to_owned());
    };
    let reply = if tracks.start_sync() {
        crate::tracks::text::SYNC_STARTED_TEXT
    } else {
        crate::tracks::text::SYNC_BUSY_TEXT
    };
    Some(reply.to_owned())
}

#[derive(Clone, Debug)]
pub struct SpeakerRoute {
    pub channel: String,
    pub context_turns: usize,
}

#[derive(Clone, Debug)]
pub struct Routes {
    pub app_channel: String,
    pub speaker: Option<SpeakerRoute>,
    pub watches: std::collections::BTreeMap<String, String>,
}

impl Routes {
    #[must_use]
    pub fn of(config: &InstanceConfig) -> Option<Self> {
        let api = config.api.as_ref()?;
        Some(Self {
            app_channel: config
                .chat
                .channel
                .clone()
                .unwrap_or_else(|| api.sessions_channel.clone()),
            speaker: config.chat.speaker.as_ref().map(|speaker| SpeakerRoute {
                channel: speaker
                    .channel
                    .clone()
                    .unwrap_or_else(|| api.completions_channel.clone()),
                context_turns: speaker.context_turns,
            }),
            watches: config
                .watches
                .iter()
                .filter(|watch| watch.has_own_session())
                .map(|watch| (watch.own_session(), watch.channel_name()))
                .chain(config.tracks.as_ref().map(|_| {
                    (
                        crate::tracks::SESSION.to_owned(),
                        crate::tracks::CHANNEL.to_owned(),
                    )
                }))
                .collect(),
        })
    }
}

pub struct HostTurns {
    host: Arc<Host>,
    history: Arc<ChatStore>,
    routes: Routes,
}

struct Planned {
    host_session: String,
    channel: String,
    turn_channel: Option<String>,
    text: String,
    opens_window: bool,
}

impl HostTurns {
    #[must_use]
    pub const fn new(host: Arc<Host>, history: Arc<ChatStore>, routes: Routes) -> Self {
        Self {
            host,
            history,
            routes,
        }
    }

    async fn run_turn(&self, turn: Turn<'_>, sink: mpsc::Sender<TurnEvent>) {
        let text = content_text(&turn.message);
        if let Some(reply) = self.command(&text) {
            let _sent = sink.send(TurnEvent::Completed(reply)).await;
            return;
        }
        if let Some(reply) = crate::local_commands::run(&self.host.config, &text).await {
            let _sent = sink.send(TurnEvent::Completed(reply.plain())).await;
            return;
        }
        let watches = self.host.watches.get().cloned();
        let rendered = watches
            .as_ref()
            .is_some_and(|watches| watches.owner_of(turn.session).is_some());
        let Ok(queued) = self.queued(turn.session) else {
            let _sent = sink
                .send(TurnEvent::Failed(ErrorKey::ChatStorageFailed))
                .await;
            return;
        };
        let (client_id, text, turn_channel) = match queued {
            Some((client_id, queued)) => (Some(client_id), queued.prompt, queued.channel),
            None => (None, text, None),
        };
        let text = match watches
            .as_ref()
            .and_then(|watches| watches.session_note(turn.session))
        {
            Some(note) => format!("{note}\n\n{text}"),
            None => text,
        };
        let planned = Planned {
            turn_channel,
            ..self.plan(turn.session, text)
        };
        let reply = self
            .running(turn.session)
            .ok()
            .and_then(|replies| replies.into_iter().next());
        if let Some(reply) = &reply {
            self.host.outcomes.begin(reply);
        }
        let observe = |event: &Event| {
            if let Some(reply) = &reply {
                self.host.outcomes.follow(reply, event, |tool| {
                    self.host.config.write_tools.is_write(tool)
                });
            }
        };
        let completed = match self.start(&planned).await {
            Ok(events) => forward(events, &sink, rendered, observe).await,
            Err(key) => {
                let _sent = sink.send(TurnEvent::Failed(key)).await;
                false
            }
        };
        if completed && planned.opens_window {
            self.host
                .delete_generations(turn.session, &planned.host_session);
        }
        if let Some(client_id) = client_id.filter(|_| completed) {
            let _forgotten = self.host.store.forget_turn(&client_id);
        }
    }

    fn running(&self, session: &str) -> Result<Vec<String>, ErrorKey> {
        let mut running = Vec::new();
        for reply_id in self
            .history
            .unfinished_in(session)
            .map_err(storage_failed)?
        {
            if self
                .history
                .get(&reply_id)
                .map_err(storage_failed)?
                .is_some_and(|reply| reply.status == Status::Streaming)
            {
                running.push(reply_id);
            }
        }
        Ok(running)
    }

    fn queued(&self, session: &str) -> Result<Option<(String, QueuedTurn)>, ErrorKey> {
        for reply_id in self.running(session)? {
            let Some(client_id) = self
                .history
                .request_of(&reply_id)
                .map_err(storage_failed)?
                .and_then(|request| request.client_id)
            else {
                continue;
            };
            if let Some(queued) = self
                .host
                .store
                .queued_turn(&client_id)
                .map_err(storage_failed)?
            {
                return Ok(Some((client_id, queued)));
            }
        }
        Ok(None)
    }

    fn command(&self, text: &str) -> Option<String> {
        sync_command(&self.host, text).or_else(|| run_command(self.host.watches.get()?, text))
    }

    fn plan(&self, session: &str, text: String) -> Planned {
        match self
            .routes
            .speaker
            .as_ref()
            .filter(|_| session == SPEAKER_SESSION)
        {
            Some(route) => self.speaker_plan(session, route, text),
            None => Planned {
                host_session: session.to_owned(),
                channel: self
                    .routes
                    .watches
                    .get(session)
                    .unwrap_or(&self.routes.app_channel)
                    .clone(),
                turn_channel: None,
                text,
                opens_window: false,
            },
        }
    }

    fn speaker_plan(&self, session: &str, route: &SpeakerRoute, text: String) -> Planned {
        let window = VoiceWindow::load(&self.host, session);
        let rotate = window.turns >= route.context_turns
            || self.prompt_changed(&window.host_session(session), &route.channel);
        let next = window.advance(rotate);
        next.save(&self.host, session);
        let host_session = next.host_session(session);
        let opens_window = !self.established(&host_session);
        let text = if opens_window {
            format!("{}{text}", self.recap(session, route.context_turns))
        } else {
            text
        };
        Planned {
            host_session,
            channel: route.channel.clone(),
            turn_channel: None,
            text,
            opens_window,
        }
    }

    fn established(&self, host_session: &str) -> bool {
        self.host
            .store
            .handle(host_session)
            .ok()
            .flatten()
            .is_some_and(|handle| handle.established)
    }

    fn prompt_changed(&self, host_session: &str, channel: &str) -> bool {
        let Some(current) = self.host.runner.prompt_fingerprint(channel) else {
            return false;
        };
        self.host
            .store
            .handle(host_session)
            .ok()
            .flatten()
            .is_some_and(|handle| {
                handle.established && handle.prompt.as_deref() != Some(current.as_str())
            })
    }

    fn recap(&self, session: &str, turns: usize) -> String {
        let scope = Scope {
            session: Some(session),
            include_alerts: false,
        };
        let (messages, _) = self
            .history
            .page_before(&scope, None, turns * 2 + 2)
            .unwrap_or_default();
        recap_text(&settled_before_last_turn(messages))
    }

    async fn start(&self, planned: &Planned) -> Result<mpsc::Receiver<Event>, ErrorKey> {
        match self
            .host
            .store
            .create(&planned.host_session, APP_SOURCE, None)
        {
            Ok(_) | Err(StoreError::Exists(_)) => {}
            Err(_) => return Err(ErrorKey::ChatStorageFailed),
        }
        let content = Value::String(planned.text.clone());
        let input = TurnInput {
            channel: planned.turn_channel.clone(),
            ..TurnInput::text(planned.text.clone())
        };
        self.host
            .turn(&planned.host_session, &planned.channel, input, &content)
            .await
            .map_err(|_| ErrorKey::ChatUpstreamUnavailable)
    }
}

const CANCEL_POLL: Duration = Duration::from_millis(20);
const CANCEL_ATTEMPTS: u32 = 250;

impl HostTurns {
    fn current_host_session(&self, session: &str) -> String {
        match self
            .routes
            .speaker
            .as_ref()
            .filter(|_| session == SPEAKER_SESSION)
        {
            Some(_) => VoiceWindow::load(&self.host, session).host_session(session),
            None => session.to_owned(),
        }
    }

    async fn cancel_turn(&self, session: &str) {
        let host_session = self.current_host_session(session);
        self.host.cancel(&host_session).await;
        for _ in 0..CANCEL_ATTEMPTS {
            if !self.host.is_active(&host_session) {
                return;
            }
            tokio::time::sleep(CANCEL_POLL).await;
        }
    }
}

impl TurnApi for HostTurns {
    fn cancel<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(self.cancel_turn(session))
    }

    fn run<'a>(&'a self, turn: Turn<'a>, sink: mpsc::Sender<TurnEvent>) -> BoxFuture<'a, ()> {
        Box::pin(self.run_turn(turn, sink))
    }

    fn title<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn patch<'a>(
        &'a self,
        _session: &'a str,
        _fields: Value,
    ) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async { Ok(()) })
    }

    fn delete<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<(), ErrorKey>> {
        Box::pin(async move {
            self.host.cancel(session).await;
            self.host
                .delete_session(session)
                .map(|_| ())
                .map_err(|_| ErrorKey::ChatStorageFailed)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoiceWindow {
    pub generation: u64,
    pub turns: usize,
}

impl VoiceWindow {
    fn load(host: &Host, session: &str) -> Self {
        let read = |key: String| host.store.setting(&key).ok().flatten();
        Self {
            generation: read(generation_key(session))
                .and_then(|value| value.parse().ok())
                .unwrap_or_default(),
            turns: read(turns_key(session))
                .and_then(|value| value.parse().ok())
                .unwrap_or_default(),
        }
    }

    #[must_use]
    pub const fn advance(self, rotate: bool) -> Self {
        if rotate {
            return Self {
                generation: self.generation + 1,
                turns: 1,
            };
        }
        Self {
            generation: self.generation,
            turns: self.turns + 1,
        }
    }

    fn save(self, host: &Host, session: &str) {
        let _ = host
            .store
            .set_setting(&generation_key(session), &self.generation.to_string());
        let _ = host
            .store
            .set_setting(&turns_key(session), &self.turns.to_string());
    }

    #[must_use]
    pub fn host_session(self, session: &str) -> String {
        match self.generation {
            0 => session.to_owned(),
            generation => format!("{session}-g{generation}"),
        }
    }
}

fn generation_key(session: &str) -> String {
    format!("chat.voice.generation.{session}")
}

fn turns_key(session: &str) -> String {
    format!("chat.voice.turns.{session}")
}

fn settled_before_last_turn(mut messages: Vec<Message>) -> Vec<Message> {
    let unanswered = messages
        .iter()
        .rposition(|message| message.role == Role::User)
        .filter(|&index| {
            messages[index + 1..]
                .iter()
                .all(|reply| reply.status != Status::Done)
        });
    if let Some(index) = unanswered {
        messages.truncate(index);
    }
    messages
        .into_iter()
        .filter(|message| message.status == Status::Done && message.role != Role::System)
        .collect()
}

#[must_use]
pub fn recap_text(messages: &[Message]) -> String {
    if messages.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = messages
        .iter()
        .map(|message| {
            let text = message.transcript.as_deref().unwrap_or(&message.text);
            format!(
                "{}: {}",
                message.role.as_str(),
                home_chat::store::truncate(text.trim(), RECAP_CHARS)
            )
        })
        .collect();
    format!("Earlier conversation:\n{}\n\n", lines.join("\n"))
}

fn content_text(message: &Value) -> String {
    match message {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn storage_failed<E>(_: E) -> ErrorKey {
    ErrorKey::ChatStorageFailed
}

async fn forward(
    mut events: mpsc::Receiver<Event>,
    sink: &mpsc::Sender<TurnEvent>,
    rendered: bool,
    observe: impl Fn(&Event) + Send,
) -> bool {
    let mut completed = false;
    while let Some(event) = events.recv().await {
        observe(&event);
        let mapped = match event {
            Event::Completed { text, .. } if rendered => {
                Some(TurnEvent::Completed(crate::watch::render_reply(&text)))
            }
            Event::TextDelta { .. } if rendered => None,
            other => turn_event(other),
        };
        let Some(mapped) = mapped else {
            continue;
        };
        completed = matches!(mapped, TurnEvent::Completed(_));
        if sink.send(mapped).await.is_err() {
            return completed;
        }
    }
    completed
}

fn turn_event(event: Event) -> Option<TurnEvent> {
    match event {
        Event::TextDelta { text } => Some(TurnEvent::Delta(text)),
        Event::ToolStarted { name, .. } => Some(TurnEvent::Tool { name, done: false }),
        Event::ToolCompleted { name, .. } => Some(TurnEvent::Tool { name, done: true }),
        Event::ToolDenied { .. } | Event::McpStatus { .. } | Event::ToolsReported { .. } => None,
        Event::Completed { text, .. } => Some(TurnEvent::Completed(text)),
        Event::Failed { kind, .. } => Some(TurnEvent::Failed(failure_key(kind))),
    }
}

#[must_use]
pub const fn failure_key(kind: FailureKind) -> ErrorKey {
    match kind {
        FailureKind::Cancelled => ErrorKey::ChatStopped,
        FailureKind::Timeout | FailureKind::Auth => ErrorKey::ChatUpstreamUnavailable,
        FailureKind::RateLimited
        | FailureKind::Agent
        | FailureKind::Crash
        | FailureKind::Protocol => ErrorKey::ChatUpstreamFailed,
    }
}

#[must_use]
pub const fn key_failure(key: ErrorKey) -> FailureKind {
    match key {
        ErrorKey::ChatStopped => FailureKind::Cancelled,
        ErrorKey::ChatUpstreamUnavailable => FailureKind::Timeout,
        _ => FailureKind::Agent,
    }
}

pub fn settled(host: &Host, reply: Result<Message, ErrorKey>) -> Result<Message, FailureKind> {
    let message = reply.map_err(key_failure)?;
    if message.status == Status::Done {
        return Ok(message);
    }
    Err(host
        .outcomes
        .of(&message.id)
        .and_then(|outcome| outcome.failure)
        .unwrap_or_else(|| key_failure(message.error.unwrap_or(ErrorKey::ChatUpstreamFailed))))
}

pub struct ChatPaths {
    pub database: PathBuf,
    pub media: PathBuf,
}

impl ChatPaths {
    #[must_use]
    pub fn of(config: &InstanceConfig) -> Self {
        Self {
            database: config
                .chat
                .database
                .clone()
                .unwrap_or_else(|| config.state_dir.join("chat.sqlite")),
            media: config
                .chat
                .media_dir
                .clone()
                .unwrap_or_else(|| config.state_dir.join("chat-media")),
        }
    }
}

#[must_use]
pub fn system_sessions(config: &InstanceConfig) -> Vec<String> {
    let speaker = config
        .chat
        .speaker
        .as_ref()
        .map(|_| SPEAKER_SESSION.to_owned());
    let alerts = config
        .chat
        .alerts
        .as_ref()
        .map(|_| ALERTS_SESSION.to_owned());
    let tracks = config
        .tracks
        .as_ref()
        .map(|_| crate::tracks::SESSION.to_owned());
    let watches = config
        .watches
        .iter()
        .filter(|watch| watch.has_own_session())
        .map(crate::watch::WatchConfig::own_session);
    speaker
        .into_iter()
        .chain(alerts)
        .chain(tracks)
        .chain(watches)
        .collect()
}

pub fn retire_orphans(config: &InstanceConfig, chat: &Chat) {
    let keep = system_sessions(config);
    let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
    match chat.retire_system_sessions(&keep) {
        Ok(retired) => {
            for session in retired {
                eprintln!(
                    "{}",
                    serde_json::json!({ "event": "system_session_retired", "session": session.id })
                );
            }
        }
        Err(key) => eprintln!(
            "{}",
            serde_json::json!({ "event": "system_session_not_retired", "error": key.as_str() })
        ),
    }
}

pub fn start(
    host: &Arc<Host>,
    history: Arc<ChatStore>,
    media: Option<Arc<home_chat::media::MediaStore>>,
) -> anyhow::Result<Arc<Chat>> {
    let config = &host.config;
    let routes = Routes::of(config).ok_or_else(|| anyhow::anyhow!("chat needs the api block"))?;
    let speaker = config.chat.speaker.as_ref().map(|speaker| SystemSession {
        id: SPEAKER_SESSION.to_owned(),
        title: speaker.title.clone(),
    });
    let alerts = config.chat.alerts.as_ref().map(|alerts| SystemSession {
        id: ALERTS_SESSION.to_owned(),
        title: alerts.title.clone(),
    });
    let stt = (!config.chat.stt_addrs.is_empty()).then(|| {
        Arc::new(home_chat::stt::Wyoming::new(
            config.chat.stt_addrs.clone(),
            home_chat::stt::STT_TIMEOUT,
        )) as Arc<dyn home_chat::stt::SpeechToText>
    });
    let turns = Arc::new(HostTurns::new(
        Arc::clone(host),
        Arc::clone(&history),
        routes,
    ));
    Chat::start(home_chat::Options {
        default_session: speaker
            .as_ref()
            .map_or_else(|| DEFAULT_SESSION.to_owned(), |speaker| speaker.id.clone()),
        store: history,
        turns,
        media,
        stt,
        push: None,
        notify: home_chat::Notify::default(),
        speaker,
        alerts,
        now: Arc::new(home_chat::system_now),
        new_id: Arc::new(home_chat::random_id),
    })
    .map_err(|error| anyhow::anyhow!("chat store: {error}"))
}

pub fn open(host: &Arc<Host>) -> anyhow::Result<Arc<Chat>> {
    let paths = ChatPaths::of(&host.config);
    let history = Arc::new(
        ChatStore::open(&paths.database).map_err(|error| anyhow::anyhow!("chat store: {error}"))?,
    );
    let media = home_chat::media::MediaStore::open(&paths.media)
        .map_err(|error| anyhow::anyhow!("chat media: {error:?}"))?;
    start(host, history, Some(Arc::new(media)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_window_rotates_into_a_new_generation() {
        let start = VoiceWindow::default();
        assert_eq!(start.host_session(SPEAKER_SESSION), "speaker");
        let full = VoiceWindow {
            generation: 0,
            turns: 6,
        };
        let rotated = full.advance(true);
        assert_eq!(
            rotated,
            VoiceWindow {
                generation: 1,
                turns: 1
            }
        );
        assert_eq!(rotated.host_session(SPEAKER_SESSION), "speaker-g1");
        assert_eq!(rotated.advance(false).turns, 2);
    }

    #[test]
    fn failures_map_to_chat_error_keys() {
        assert_eq!(failure_key(FailureKind::Cancelled), ErrorKey::ChatStopped);
        assert_eq!(
            failure_key(FailureKind::Auth),
            ErrorKey::ChatUpstreamUnavailable
        );
        assert_eq!(
            failure_key(FailureKind::Crash),
            ErrorKey::ChatUpstreamFailed
        );
    }
}
