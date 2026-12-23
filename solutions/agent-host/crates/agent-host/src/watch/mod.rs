mod config;
pub mod mcp;
pub mod schedule;
mod state;
pub mod text;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use home_chat::model::{Card as CardView, CardReply, CardState};
use home_chat::palette::{HeaderAction, HeaderActionKind, HeaderKind, SessionHeader};
use home_chat::suggestions::Suggestion;
use home_chat::{Chat, SystemSession};
use home_secret::Token;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub use config::{
    CHANNEL_PREFIX, ChatRef, Followup, SESSION_PREFIX, WatchAction, WatchConfig, base_channel,
    check_connectors, derive_channel, install_channels, validate,
};
pub use state::{Item, ItemStatus, Link, Reply, Report, WatchState};
use state::{StateFault, StateFiles};

use crate::host::{Host, HostError};
use crate::runner::{BoxFuture, Event, FailureKind, McpAuth, TurnInput};
pub use crate::telegram::fill;

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

const RUN_SOURCE: &str = "watch";
const STATE_DIR: &str = "watches";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(900);
const STARTUP_DELAY_MS: i64 = 30_000;
const BUSY_PAUSE: Duration = Duration::from_secs(5);
const MAX_ITEMS: usize = 50;
const CARD_CHARS: usize = 3800;
const DETAIL_CHARS: usize = 600;
const HEADER_ERROR_CHARS: usize = 120;
const NOTE_ITEMS: usize = 10;
const NOTE_TITLE_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    Runner,
    Timeout,
    Unparsable,
    NeedsAuth,
    ToolMissing,
    Delivery,
    Other,
}

impl FailureCode {
    const fn label(self) -> &'static str {
        match self {
            Self::Runner => text::KIND_RUNNER,
            Self::Timeout => text::KIND_TIMEOUT,
            Self::Unparsable => text::KIND_UNPARSABLE,
            Self::NeedsAuth => text::KIND_NEEDS_AUTH,
            Self::ToolMissing => text::KIND_TOOL_MISSING,
            Self::Delivery => text::KIND_DELIVERY,
            Self::Other => text::KIND_OTHER,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub kind: FailureCode,
    pub detail: String,
    pub signature: String,
}

impl Failure {
    fn new(kind: FailureCode, subject: &str, detail: &str) -> Self {
        let code = serde_json::to_value(kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        Self {
            kind,
            detail: home_chat::store::truncate(detail.trim(), DETAIL_CHARS),
            signature: format!("{code}:{subject}"),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct RunOutcome {
    pub delivered: usize,
    pub updated: usize,
    pub stale: usize,
    pub pending: usize,
    pub failures: Vec<Failure>,
    pub skipped: bool,
}

impl RunOutcome {
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        self.failures.is_empty()
            && self.delivered == 0
            && self.updated == 0
            && self.stale == 0
            && self.pending == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    Manual,
    Scheduled,
}

impl Trigger {
    fn mark(self, state: &mut WatchState, now: i64) {
        if self == Self::Scheduled {
            state.last_tick = Some(now);
            state.last_scheduled = Some(now);
        } else if state.last_scheduled.is_none() {
            state.last_scheduled = state.schedule_anchor();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Poll,
    Followup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    Unknown,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub watch: String,
    pub key: String,
    pub text: String,
    pub actions: Vec<(String, String)>,
    pub reply_to: Option<i64>,
    pub view: home_chat::model::Card,
    pub chat: Option<i64>,
}

pub trait Delivery: Send + Sync {
    fn card<'a>(&'a self, card: &'a Card) -> BoxFuture<'a, Option<i64>>;

    fn escalate<'a>(&'a self, text: &'a str) -> BoxFuture<'a, ()>;

    fn update<'a>(
        &'a self,
        _message: i64,
        _text: &'a str,
        _view: &'a home_chat::model::Card,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }

    fn update_in<'a>(
        &'a self,
        _chat: i64,
        _message: i64,
        _text: &'a str,
        _view: &'a home_chat::model::Card,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }

    fn check<'a>(&'a self, _chat: &'a ChatRef) -> BoxFuture<'a, Result<i64, String>> {
        Box::pin(async { Err(text::NO_TELEGRAM_TEXT.to_owned()) })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatStatus {
    pub chat: String,
    pub resolved: Option<i64>,
    pub ok: bool,
    pub error: Option<String>,
}

impl ChatStatus {
    #[must_use]
    pub fn usable(&self) -> Option<i64> {
        self.resolved.filter(|_| self.ok)
    }
}

pub const SEND_ACTION: &str = "reply-send";
pub const EDIT_ACTION: &str = "reply-edit";
pub const SKIP_ACTION: &str = "reply-skip";
pub const PROMOTE_ACTION: &str = "to-track";

#[must_use]
pub fn reply_buttons() -> Vec<(String, String)> {
    [
        (SEND_ACTION, text::SEND_LABEL),
        (EDIT_ACTION, text::EDIT_LABEL),
        (SKIP_ACTION, text::SKIP_LABEL),
    ]
    .into_iter()
    .map(|(id, label)| (id.to_owned(), label.to_owned()))
    .collect()
}

#[must_use]
pub fn send_turn_text(reply: &Reply) -> String {
    format!(
        "{}\n{}",
        text::SEND_RULE,
        json!({ "target": reply.target.trim(), "text": reply.draft })
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pressed {
    Turn(WatchTurn),
    Notice(String),
    Edit,
    Swap {
        actions: Vec<(String, String)>,
        note: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchTurn {
    pub session: String,
    pub label: String,
    pub text: String,
    pub shown: Option<String>,
    pub channel: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WatchStatus {
    pub id: String,
    pub title: String,
    pub runs: u64,
    pub running: bool,
    pub last_run: Option<String>,
    pub last_success: Option<String>,
    pub last_error: Option<String>,
    pub next_run: Option<String>,
    pub sleep_until: Option<String>,
    pub pending: usize,
    pub session: String,
    pub last_notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telegram_chat: Option<ChatStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telegram_threads: Option<crate::threads::Linked>,
}

pub struct Watches {
    host: Arc<Host>,
    chat: Arc<Chat>,
    configs: RwLock<Vec<WatchConfig>>,
    reloaded: tokio::sync::Notify,
    states: StateFiles,
    clock: Clock,
    delivery: Mutex<Option<Arc<dyn Delivery>>>,
    routes: Mutex<HashMap<String, ChatStatus>>,
    running: Arc<Mutex<HashSet<String>>>,
    finished: Arc<tokio::sync::Notify>,
    tool_token: Mutex<Option<Token>>,
}

struct Running {
    set: Arc<Mutex<HashSet<String>>>,
    finished: Arc<tokio::sync::Notify>,
    id: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        self.finished.notify_waiters();
    }
}

const REFRESH_GRACE: Duration = Duration::from_secs(30);

#[must_use]
pub fn run_limit(watch: &WatchConfig) -> Duration {
    watch
        .timeout
        .map_or(DEFAULT_TIMEOUT, |span| Duration::from_secs(span.0))
}

fn failure_line(failure: &Failure) -> String {
    format!("{}: {}", failure.kind.label(), failure.detail)
}

#[must_use]
pub fn summary_suggestions(id: &str) -> Vec<Suggestion> {
    vec![
        Suggestion::new(text::MORE_LABEL, text::MORE_REQUEST),
        Suggestion::new(text::RUN_AGAIN_LABEL, format!("/run {id}")),
    ]
}

#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(home_chat::system_now)
}

fn rfc3339(millis: i64) -> Option<String> {
    jiff::Timestamp::from_millisecond(millis)
        .ok()
        .map(|stamp| stamp.to_string())
}

fn mcp_prefix(server: &str) -> String {
    let normalized: String = server
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("mcp__{normalized}__")
}

fn uses_server(watch: &WatchConfig, server: &str) -> bool {
    let prefix = mcp_prefix(server);
    watch
        .tools
        .iter()
        .chain(&watch.connectors)
        .any(|pattern| pattern.starts_with(&prefix) || crate::policy::matches(pattern, &prefix))
}

fn due_followups(watch: &WatchConfig, state: &WatchState, now: i64) -> Vec<String> {
    if watch.followup.is_none() {
        return Vec::new();
    }
    state
        .pending
        .iter()
        .filter(|(_, pending)| pending.next_check <= now)
        .map(|(key, _)| key.clone())
        .collect()
}

fn followup_due(watch: &WatchConfig, item: &Item, now: i64) -> i64 {
    item.followup_due
        .as_deref()
        .and_then(|due| due.parse::<jiff::Timestamp>().ok())
        .map(jiff::Timestamp::as_millisecond)
        .or_else(|| {
            watch
                .followup
                .as_ref()
                .map(|followup| now.saturating_add(followup.after.millis()))
        })
        .unwrap_or(now)
}

fn next_wake(watch: &WatchConfig, state: &WatchState, now: i64) -> i64 {
    let last = state.schedule_anchor();
    let scheduled = watch.schedule.next(last, now, &watch.zone());
    let Some(until) = state.sleep_until.filter(|until| *until > now) else {
        return scheduled;
    };
    let followup = watch.followup.as_ref().and_then(|_| {
        state
            .pending
            .values()
            .map(|pending| pending.next_check)
            .min()
    });
    let resume = scheduled.max(until);
    followup.map_or(resume, |check| resume.min(check))
}

#[must_use]
pub fn render_reply(reply: &str) -> String {
    let Some(report) = Report::parse(reply).filter(|report| !report.items.is_empty()) else {
        return reply.to_owned();
    };
    let mut cards: Vec<String> = report
        .items
        .iter()
        .take(MAX_ITEMS)
        .map(|item| card_text(item, None))
        .collect();
    if !report.notes.trim().is_empty() {
        cards.push(format!("{}\n{}", text::NOTES_LABEL, report.notes.trim()));
    }
    cards.join(text::CARD_SEPARATOR)
}

#[must_use]
pub fn outcome_text(id: &str, outcome: &RunOutcome) -> Option<String> {
    if outcome.is_quiet() {
        return None;
    }
    Some(if outcome.failures.is_empty() {
        fill(
            text::DONE_TEXT,
            &[
                ("id", id),
                ("delivered", &outcome.delivered.to_string()),
                ("pending", &outcome.pending.to_string()),
            ],
        )
    } else {
        fill(text::FAILED_TEXT, &[("id", id)])
    })
}

#[must_use]
pub fn card_text(item: &Item, mark: Option<&str>) -> String {
    let mut lines: Vec<String> = mark.map(str::to_owned).into_iter().collect();
    let title = if item.title.trim().is_empty() {
        item.key.as_str()
    } else {
        item.title.trim()
    };
    lines.push(crate::markup::bold_line(title));
    if !item.verdict.trim().is_empty() {
        lines.push(item.verdict.trim().to_owned());
    }
    let body_at = lines.len();
    if let Some(links) = links_line(&item.links) {
        lines.push(String::new());
        lines.push(links);
    }
    if let Some(reply) = &item.reply {
        lines.push(String::new());
        lines.push(reply_text(reply));
    }
    let summary = item.summary.trim();
    let rest = lines.join("\n").chars().count();
    let room = CARD_CHARS.saturating_sub(rest + 3);
    if !summary.is_empty() && room > 0 {
        let summary = home_chat::store::truncate(summary, room);
        lines.splice(body_at..body_at, [String::new(), summary]);
    }
    lines.join("\n")
}

#[must_use]
pub fn card_view(item: &Item, mark: Option<&str>, actions: &[(String, String)]) -> CardView {
    let title = if item.title.trim().is_empty() {
        item.key.as_str()
    } else {
        item.title.trim()
    };
    let view = CardView {
        title: title.to_owned(),
        meta: Some(item.verdict.trim().to_owned()).filter(|verdict| !verdict.is_empty()),
        body: home_chat::store::truncate(item.summary.trim(), CARD_CHARS),
        links: crate::cards::links_of(&item.links),
        actions: crate::cards::actions_of(actions),
        reply: item.reply.as_ref().map(|reply| CardReply {
            label: reply_place(reply),
            draft: reply.draft.trim().to_owned(),
        }),
        state: CardState::Open,
        state_note: None,
    };
    match mark {
        Some(mark) => view.without(&[]).noted(mark),
        None => view,
    }
}

#[must_use]
pub fn links_line(links: &[Link]) -> Option<String> {
    let links: Vec<String> = links
        .iter()
        .filter(|link| !link.url.trim().is_empty())
        .map(|link| crate::markup::link(&link.label, &link.url))
        .collect();
    crate::markup::links_line(text::LINKS_LABEL, &links)
}

#[must_use]
pub fn reply_text(reply: &Reply) -> String {
    let mut lines = vec![fill(text::REPLY_LABEL, &[("target", &reply_place(reply))])];
    lines.extend(reply.draft.trim().lines().map(crate::markup::italic));
    lines.join("\n")
}

#[must_use]
pub fn reply_place(reply: &Reply) -> String {
    let label = readable_place(&reply.label);
    if !label.is_empty() {
        return label;
    }
    let target = reply.target.trim();
    if let Some(channel) = channel_name(target) {
        return if is_thread(target) {
            fill(text::REPLY_THREAD, &[("channel", &channel)])
        } else {
            channel
        };
    }
    if is_direct(target) {
        return text::REPLY_DM.to_owned();
    }
    let readable = readable_place(target);
    if readable.is_empty() {
        text::REPLY_SOMEWHERE.to_owned()
    } else {
        readable
    }
}

const PLACE_PUNCTUATION: &[char] = &['(', ')', '<', '>', '@', ',', '.', ':', ';', '!', '|'];
const PLACE_TAIL: &[char] = &[',', ';', ':', '-', '—', '→', ' '];

fn bare(token: &str) -> &str {
    token.trim_matches(PLACE_PUNCTUATION)
}

fn is_raw_id(token: &str) -> bool {
    let token = bare(token);
    token.chars().count() >= 8
        && token.starts_with(|first: char| first.is_ascii_uppercase())
        && token.chars().any(|character| character.is_ascii_digit())
        && token
            .chars()
            .all(|character| character.is_ascii_uppercase() || character.is_ascii_digit())
}

fn is_stamp(token: &str) -> bool {
    let token = token.trim_matches(|character| matches!(character, '(' | ')' | ',' | ';'));
    let digits = token.chars().filter(char::is_ascii_digit).count();
    let separated = token.chars().any(|character| !character.is_ascii_digit());
    digits >= 2
        && (separated || digits >= 6)
        && token
            .chars()
            .all(|character| character.is_ascii_digit() || ".-:+/TZ".contains(character))
}

fn is_message_stamp(token: &str) -> bool {
    bare(token)
        .split_once('.')
        .is_some_and(|(seconds, fraction)| {
            seconds.len() >= 9
                && !fraction.is_empty()
                && seconds
                    .chars()
                    .chain(fraction.chars())
                    .all(|character| character.is_ascii_digit())
        })
}

fn readable_place(text: &str) -> String {
    let kept: Vec<String> = text
        .split_whitespace()
        .filter(|token| !is_raw_id(token) && !is_stamp(token) && !token.contains("://"))
        .map(|token| {
            token
                .chars()
                .filter(|character| !matches!(character, '*' | '_' | '`' | '[' | ']'))
                .collect::<String>()
        })
        .filter(|token| !matches!(token.as_str(), "" | "(" | ")" | "()" | "," | "|"))
        .collect();
    kept.join(" ")
        .replace("()", "")
        .replace(" ,", ",")
        .trim_matches(PLACE_TAIL)
        .trim()
        .to_owned()
}

fn channel_name(target: &str) -> Option<String> {
    target.split_whitespace().find_map(|token| {
        let name = bare(token).strip_prefix('#')?;
        (!name.is_empty()
            && name
                .chars()
                .all(|character| character.is_alphanumeric() || matches!(character, '-' | '_')))
        .then(|| format!("#{name}"))
    })
}

fn is_thread(target: &str) -> bool {
    let lower = target.to_lowercase();
    ["thread", "тред", "ветк"]
        .iter()
        .any(|word| lower.contains(word))
        || target.split_whitespace().any(is_message_stamp)
}

fn is_direct(target: &str) -> bool {
    let lower = target.to_lowercase();
    lower
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| matches!(word, "dm" | "direct" | "im"))
        || lower.contains("личн")
        || target
            .split_whitespace()
            .any(|token| is_raw_id(token) && bare(token).starts_with(['U', 'W', 'D']))
}

#[must_use]
pub fn item_context(item: &Item) -> String {
    serde_json::to_string_pretty(item).unwrap_or_else(|_| item.key.clone())
}

impl Watches {
    pub fn start(host: Arc<Host>, chat: Arc<Chat>, clock: Clock) -> anyhow::Result<Arc<Self>> {
        let configs = host.config.watches.clone();
        let dir = host.config.state_dir.join(STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        for watch in configs.iter().filter(|watch| watch.has_own_session()) {
            let session = SystemSession {
                id: watch.own_session(),
                title: watch.session_title.clone(),
            };
            chat.ensure_system_session(&session, home_chat::model::SessionKind::Watch)
                .map_err(|key| anyhow::anyhow!("watch {}: {}", watch.id, key.as_str()))?;
        }
        Ok(Arc::new(Self {
            host,
            chat,
            configs: RwLock::new(configs),
            reloaded: tokio::sync::Notify::new(),
            states: StateFiles::new(dir),
            clock,
            delivery: Mutex::new(None),
            routes: Mutex::default(),
            running: Arc::default(),
            finished: Arc::default(),
            tool_token: Mutex::new(None),
        }))
    }

    pub fn post_summary(
        &self,
        id: &str,
    ) -> impl FnOnce(RunOutcome) -> BoxFuture<'static, ()> + Send + 'static {
        let chat = Arc::clone(&self.chat);
        let session = self.delivery_session(id);
        let id = id.to_owned();
        move |outcome| {
            Box::pin(async move {
                if let Some(summary) = outcome_text(&id, &outcome) {
                    let _posted =
                        chat.post_suggested(&session, &summary, &summary_suggestions(&id), true);
                }
            })
        }
    }

    pub fn post_text_summary(
        &self,
        id: &str,
    ) -> impl FnOnce(String) -> BoxFuture<'static, ()> + Send + 'static {
        let chat = Arc::clone(&self.chat);
        let session = self.delivery_session(id.trim());
        let suggestions = summary_suggestions(id.trim());
        move |summary| {
            Box::pin(async move {
                let _posted = chat.post_suggested(&session, &summary, &suggestions, true);
            })
        }
    }

    #[must_use]
    pub fn delivery_session(&self, id: &str) -> String {
        self.config(id)
            .map_or_else(|| format!("{SESSION_PREFIX}{id}"), |watch| watch.session())
    }

    #[must_use]
    pub fn session_note(&self, session: &str) -> Option<String> {
        let notes: Vec<String> = self
            .configs()
            .iter()
            .filter(|watch| watch.session() == session)
            .map(|watch| self.watch_note(watch))
            .collect();
        (!notes.is_empty()).then(|| notes.join("\n\n"))
    }

    fn watch_note(&self, watch: &WatchConfig) -> String {
        let state = self.state(&watch.id);
        let recent: Vec<String> = state
            .recent
            .iter()
            .rev()
            .take(NOTE_ITEMS)
            .filter_map(|key| state.items.get(key))
            .map(|item| {
                let title = if item.title.trim().is_empty() {
                    item.key.as_str()
                } else {
                    item.title.trim()
                };
                format!("- {}", home_chat::store::truncate(title, NOTE_TITLE_CHARS))
            })
            .collect();
        let template = if watch.has_own_session() {
            text::SESSION_NOTE
        } else {
            text::SHARED_SESSION_NOTE
        };
        let mut note = fill(
            template,
            &[("id", &watch.id), ("title", watch.session_title.trim())],
        );
        if !recent.is_empty() {
            note.push('\n');
            note.push_str(text::SESSION_NOTE_RECENT);
            note.push('\n');
            note.push_str(&recent.join("\n"));
        }
        note
    }

    pub fn set_tool_token(&self, token: String) {
        *self
            .tool_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Token::new(token));
    }

    #[must_use]
    pub fn tool_token(&self) -> Option<Token> {
        self.tool_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_delivery(&self, delivery: Arc<dyn Delivery>) {
        *self.delivery.lock().unwrap_or_else(PoisonError::into_inner) = Some(delivery);
    }

    #[must_use]
    pub fn delivery(&self) -> Option<Arc<dyn Delivery>> {
        self.delivery
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn configs(&self) -> Vec<WatchConfig> {
        self.configs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn config(&self, id: &str) -> Option<WatchConfig> {
        self.configs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|watch| watch.id == id)
            .cloned()
    }

    #[must_use]
    pub fn owner_of(&self, session: &str) -> Option<WatchConfig> {
        self.configs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|watch| watch.has_own_session() && watch.own_session() == session)
            .cloned()
    }

    pub fn replace(&self, configs: Vec<WatchConfig>) {
        for watch in configs.iter().filter(|watch| watch.has_own_session()) {
            let session = SystemSession {
                id: watch.own_session(),
                title: watch.session_title.clone(),
            };
            if let Err(key) = self
                .chat
                .ensure_system_session(&session, home_chat::model::SessionKind::Watch)
            {
                eprintln!(
                    "{}",
                    json!({ "event": "watch_session_not_updated", "watch": watch.id, "error": key.as_str() })
                );
            }
        }
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|id, status| {
                configs.iter().any(|watch| {
                    &watch.id == id
                        && watch
                            .telegram_chat
                            .as_ref()
                            .is_some_and(|target| target.label() == status.chat)
                })
            });
        *self.configs.write().unwrap_or_else(PoisonError::into_inner) = configs;
        self.reloaded.notify_waiters();
    }

    #[must_use]
    pub fn chat_status(&self, id: &str) -> Option<ChatStatus> {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    #[must_use]
    pub fn card_chats(&self) -> Vec<i64> {
        let mut chats: Vec<i64> = self
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter_map(|status| status.resolved)
            .collect();
        chats.sort_unstable();
        chats.dedup();
        chats
    }

    fn set_route(&self, id: &str, status: ChatStatus) {
        if !status.ok {
            eprintln!(
                "{}",
                json!({ "event": "watch_chat_unavailable", "watch": id, "chat": status.chat, "error": status.error })
            );
        }
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned(), status);
    }

    pub async fn check_targets(&self) {
        for watch in self.configs() {
            if watch.telegram_chat.is_some() {
                self.check_target(&watch).await;
            }
        }
    }

    async fn check_target(&self, watch: &WatchConfig) -> Option<i64> {
        let target = watch.telegram_chat.as_ref()?;
        let checked = match self.delivery() {
            Some(delivery) => delivery.check(target).await,
            None => Err(text::NO_TELEGRAM_TEXT.to_owned()),
        };
        let status = match checked {
            Ok(resolved) => ChatStatus {
                chat: target.label(),
                resolved: Some(resolved),
                ok: true,
                error: None,
            },
            Err(error) => ChatStatus {
                chat: target.label(),
                resolved: target.id(),
                ok: false,
                error: Some(error),
            },
        };
        let usable = status.usable();
        self.set_route(&watch.id, status);
        usable
    }

    fn route(&self, watch: &WatchConfig) -> Option<i64> {
        let target = watch.telegram_chat.as_ref()?;
        self.chat_status(&watch.id)
            .filter(|status| status.chat == target.label())
            .and_then(|status| status.usable())
    }

    fn mark_undelivered(&self, watch: &WatchConfig, chat: i64) {
        let label = watch
            .telegram_chat
            .as_ref()
            .map_or_else(|| chat.to_string(), ChatRef::label);
        self.set_route(
            &watch.id,
            ChatStatus {
                chat: label,
                resolved: Some(chat),
                ok: false,
                error: Some(text::CHAT_SEND_FAILED_TEXT.to_owned()),
            },
        );
    }

    fn route_failure(&self, watch: &WatchConfig) -> Option<Failure> {
        let target = watch.telegram_chat.as_ref()?;
        let status = self.chat_status(&watch.id)?;
        if status.ok {
            return None;
        }
        Some(Failure::new(
            FailureCode::Delivery,
            &target.label(),
            &format!("{}: {}", target.label(), status.error.unwrap_or_default()),
        ))
    }

    #[must_use]
    pub fn state(&self, id: &str) -> WatchState {
        self.states.get(id)
    }

    fn state_failure(&self, id: &str) -> Option<Failure> {
        self.states.take_fault(id).map(|fault| match fault {
            StateFault::Damaged(error) => Failure::new(
                FailureCode::Other,
                "state-damaged",
                &fill(text::STATE_DAMAGED_TEXT, &[("error", &error)]),
            ),
            StateFault::Unsaved(error) => Failure::new(
                FailureCode::Other,
                "state-unsaved",
                &fill(text::STATE_UNSAVED_TEXT, &[("error", &error)]),
            ),
        })
    }

    fn begin(&self, id: &str) -> Option<Running> {
        let inserted = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned());
        inserted.then(|| {
            self.publish_header(id, true);
            Running {
                set: Arc::clone(&self.running),
                finished: Arc::clone(&self.finished),
                id: id.to_owned(),
            }
        })
    }

    #[must_use]
    pub fn header(&self, session: &str) -> Option<SessionHeader> {
        let watch = self.owner_of(session)?;
        let running = self.is_running(&watch.id);
        Some(self.header_of(&watch, running))
    }

    fn header_of(&self, watch: &WatchConfig, running: bool) -> SessionHeader {
        let state = self.state(&watch.id);
        let now = (self.clock)();
        SessionHeader {
            session_id: watch.own_session(),
            kind: HeaderKind::Watch,
            title: watch.session_title.clone(),
            next_run: Some(next_wake(watch, &state, now)),
            running,
            last_run: state.last_run,
            last_error: state
                .last_error
                .as_deref()
                .map(|error| home_chat::store::truncate(error.trim(), HEADER_ERROR_CHARS)),
            counts: Vec::new(),
            actions: vec![HeaderAction {
                kind: HeaderActionKind::Run,
                label: text::RUN_NOW_LABEL.to_owned(),
                watch_id: Some(watch.id.clone()),
                command: Some(format!("/run {}", watch.id)),
            }],
        }
    }

    fn publish_header(&self, id: &str, running: bool) {
        if let Some(watch) = self.config(id).filter(WatchConfig::has_own_session) {
            self.chat.publish_header(self.header_of(&watch, running));
        }
    }

    fn is_running(&self, id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
    }

    pub async fn refresh(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let watch = self
            .config(id)
            .ok_or_else(|| fill(text::UNKNOWN_TEXT, &[("id", id)]))?;
        let limit = run_limit(&watch).saturating_add(REFRESH_GRACE);
        let waited = match self.begin(id) {
            Some(running) => {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                let watches = Arc::clone(self);
                tokio::spawn(async move {
                    let outcome = watches.run_reserved(&watch, running, Trigger::Manual).await;
                    let _sent = sender.send(outcome);
                });
                tokio::time::timeout(limit, receiver)
                    .await
                    .map(|received| match received {
                        Ok(outcome) => outcome.failures.first().map(failure_line),
                        Err(_) => Some(text::REFRESH_LOST_TEXT.to_owned()),
                    })
            }
            None => tokio::time::timeout(limit, self.wait_idle(id))
                .await
                .map(|()| self.state(id).last_error),
        };
        match waited {
            Ok(None) => Ok(()),
            Ok(Some(error)) => Err(error),
            Err(_) => Err(fill(
                text::REFRESH_TIMEOUT_TEXT,
                &[("seconds", &limit.as_secs().to_string())],
            )),
        }
    }

    async fn wait_idle(&self, id: &str) {
        loop {
            let notified = self.finished.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.is_running(id) {
                return;
            }
            notified.await;
        }
    }

    pub async fn run_now(&self, id: &str) -> Result<RunOutcome, RunError> {
        self.run(id, Trigger::Manual).await
    }

    pub async fn run_scheduled(&self, id: &str) -> Result<RunOutcome, RunError> {
        self.run(id, Trigger::Scheduled).await
    }

    pub fn start_run<F>(self: &Arc<Self>, id: &str, done: F) -> Result<(), RunError>
    where
        F: FnOnce(RunOutcome) -> BoxFuture<'static, ()> + Send + 'static,
    {
        let watch = self.config(id).ok_or(RunError::Unknown)?;
        let running = self.begin(id).ok_or(RunError::Busy)?;
        let watches = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = watches.run_reserved(&watch, running, Trigger::Manual).await;
            done(outcome).await;
        });
        Ok(())
    }

    pub fn run_command<F>(self: &Arc<Self>, id: Option<&str>, done: F) -> String
    where
        F: FnOnce(String) -> BoxFuture<'static, ()> + Send + 'static,
    {
        let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else {
            return self.run_list();
        };
        let owned = id.to_owned();
        let started = self.start_run(id, move |outcome| match outcome_text(&owned, &outcome) {
            Some(summary) => done(summary),
            None => Box::pin(async {}),
        });
        match started {
            Ok(()) => fill(text::STARTED_TEXT, &[("id", id)]),
            Err(RunError::Busy) => fill(text::BUSY_TEXT, &[("id", id)]),
            Err(RunError::Unknown) => fill(text::UNKNOWN_TEXT, &[("id", id)]),
        }
    }

    #[must_use]
    pub fn run_list(&self) -> String {
        let statuses = self.statuses();
        if statuses.is_empty() {
            return text::NONE_TEXT.to_owned();
        }
        let lines: Vec<String> = statuses
            .iter()
            .map(|status| {
                let next = if status.running {
                    text::RUNNING_NOW_TEXT
                } else {
                    status.next_run.as_deref().unwrap_or(text::NEVER_TEXT)
                };
                fill(
                    text::RUN_LIST_LINE,
                    &[
                        ("id", &status.id),
                        ("title", &status.title),
                        ("next_run", next),
                    ],
                )
            })
            .collect();
        format!(
            "{}\n{}\n\n{}",
            text::RUN_LIST_HEADER,
            lines.join("\n"),
            text::RUN_USAGE_TEXT
        )
    }

    async fn run(&self, id: &str, trigger: Trigger) -> Result<RunOutcome, RunError> {
        let watch = self.config(id).ok_or(RunError::Unknown)?;
        let running = self.begin(id).ok_or(RunError::Busy)?;
        Ok(self.run_reserved(&watch, running, trigger).await)
    }

    async fn run_reserved(
        &self,
        watch: &WatchConfig,
        _running: Running,
        trigger: Trigger,
    ) -> RunOutcome {
        let id = watch.id.as_str();
        if trigger == Trigger::Scheduled
            && self
                .host
                .config
                .tracks
                .as_ref()
                .and_then(|tracks| tracks.refresh_watch.as_deref())
                == Some(id)
            && let Some(tracks) = self.host.tracks.get()
        {
            tracks.resolve_github().await;
        }
        let now = (self.clock)();
        let mut outcome = RunOutcome::default();
        self.expire_stale(watch, now, &mut outcome).await;
        let state = self.states.change(id, |state| {
            state.drop_expired(now);
            state.clone()
        });
        let due = due_followups(watch, &state, now);
        let phase = if trigger == Trigger::Scheduled && state.sleeping(now) {
            Phase::Followup
        } else {
            Phase::Poll
        };
        if phase == Phase::Followup && due.is_empty() {
            outcome.skipped = true;
            outcome.pending = self.states.change(id, |state| {
                trigger.mark(state, now);
                state.pending.len()
            });
            self.publish_header(id, false);
            return outcome;
        }
        let channel = match phase {
            Phase::Poll => watch.poll_channel(),
            Phase::Followup => watch.followup_channel(),
        };
        if watch.telegram_chat.is_some() && self.route(watch).is_none() {
            self.check_target(watch).await;
        }
        let prompt = Self::prompt(watch, &state, &due, now, phase);
        let Some((report, mut failures)) = self.ask(watch, state.runs, &channel, prompt).await
        else {
            eprintln!(
                "{}",
                json!({ "event": "watch_run_skipped_busy", "watch": watch.id })
            );
            outcome.skipped = true;
            outcome.pending = self.states.change(id, |state| {
                trigger.mark(state, now);
                state.last_notes = Some(text::SESSION_BUSY_NOTE.to_owned());
                state.pending.len()
            });
            self.publish_header(id, false);
            return outcome;
        };
        let cut = match &report {
            Some(report) => self.apply(watch, report, now, &mut outcome).await,
            None => false,
        };
        if cut {
            failures.push(Failure::new(
                FailureCode::Other,
                "items",
                &fill(text::ITEMS_CUT_TEXT, &[("limit", &MAX_ITEMS.to_string())]),
            ));
        }
        failures.extend(self.route_failure(watch));
        failures.extend(self.state_failure(id));
        let escalated = self.escalate(watch, &failures).await;
        let cursor = self.state(id).cursor;
        outcome.pending = self.states.change(id, |state| {
            if let Some(report) = &report {
                Self::keep_hints(watch, state, report, now, phase);
                if cut {
                    state.cursor.clone_from(&cursor);
                    state.sleep_until = None;
                }
            }
            if let Some(followup) = &watch.followup {
                for key in &due {
                    if let Some(pending) = state.pending.get_mut(key)
                        && pending.next_check <= now
                    {
                        pending.next_check = now.saturating_add(followup.after.millis());
                    }
                }
            }
            trigger.mark(state, now);
            state.escalated = escalated;
            state.runs += 1;
            state.last_run = Some(now);
            state.last_error = failures.first().map(failure_line);
            if failures.is_empty() {
                state.last_success = Some(now);
            }
            state.pending.len()
        });
        outcome.failures = failures;
        self.publish_header(id, false);
        outcome
    }

    fn keep_hints(
        watch: &WatchConfig,
        state: &mut WatchState,
        report: &Report,
        now: i64,
        phase: Phase,
    ) {
        state.merge_cache(report.cache.clone(), now);
        if let Some(cursor) = &report.cursor {
            state.cursor = Some(cursor.clone()).filter(|cursor| !cursor.is_empty());
        }
        let latest = now.saturating_add(watch.max_sleep.millis());
        match report.sleep_until_millis() {
            Some(until) => {
                state.sleep_until = Some(until.min(latest)).filter(|until| *until > now);
            }
            None if phase == Phase::Poll => state.sleep_until = None,
            None => {}
        }
    }

    #[must_use]
    pub fn prompt_envelope(state: &WatchState, due: &[String], now: i64) -> String {
        let mut envelope = serde_json::Map::new();
        envelope.insert("now".into(), json!(rfc3339(now).unwrap_or_default()));
        if let Some(cursor) = &state.cursor {
            envelope.insert("cursor".into(), json!(cursor));
        }
        if !state.cache.is_empty() {
            let cache: serde_json::Map<String, Value> = state
                .cache
                .iter()
                .map(|(name, entry)| (name.clone(), entry.value.clone()))
                .collect();
            envelope.insert("cache".into(), Value::Object(cache));
        }
        if !state.pending.is_empty() {
            let pending: serde_json::Map<String, Value> = state
                .pending
                .iter()
                .map(|(key, pending)| {
                    (
                        key.clone(),
                        json!(rfc3339(pending.next_check).unwrap_or_default()),
                    )
                })
                .collect();
            envelope.insert("pending".into(), Value::Object(pending));
        }
        if !due.is_empty() {
            envelope.insert("due".into(), json!(due));
        }
        format!(
            "{} {}\n{}",
            text::STATE_HEADER,
            Value::Object(envelope),
            text::RESULT_CONTRACT
        )
    }

    fn prompt(
        watch: &WatchConfig,
        state: &WatchState,
        due: &[String],
        now: i64,
        phase: Phase,
    ) -> String {
        let mut parts = Vec::new();
        if phase == Phase::Poll {
            parts.push(watch.prompt.trim().to_owned());
        }
        if let (Some(followup), false) = (&watch.followup, due.is_empty()) {
            parts.push(followup.prompt.trim().to_owned());
        }
        parts.push(Self::prompt_envelope(state, due, now));
        parts.join("\n\n")
    }

    async fn ask(
        &self,
        watch: &WatchConfig,
        run: u64,
        channel: &str,
        prompt: String,
    ) -> Option<(Option<Report>, Vec<Failure>)> {
        let session = format!("{}-run-{run}", watch.own_session());
        let _created = self.host.store.create(&session, RUN_SOURCE, None);
        let content = Value::String(prompt.clone());
        let limit = run_limit(watch);
        let started = self
            .host
            .turn_within(&session, channel, TurnInput::text(prompt), &content, limit)
            .await;
        let mut events = match started {
            Ok(events) => events,
            Err(HostError::Busy(_)) => return None,
            Err(error) => {
                let _removed = self.host.delete_session(&session);
                return Some((
                    None,
                    vec![Failure::new(
                        FailureCode::Runner,
                        "start",
                        &error.to_string(),
                    )],
                ));
            }
        };
        let mut failures = Vec::new();
        let mut reply = None;
        let configured = &self.host.config.mcp_servers;
        let collected = tokio::time::timeout(limit, async {
            while let Some(event) = events.recv().await {
                match event {
                    Event::ToolDenied { name } => {
                        failures.push(Failure::new(FailureCode::ToolMissing, &name, &name));
                    }
                    Event::McpStatus { server, status }
                        if status != McpAuth::Connected
                            && !configured.contains_key(&server)
                            && uses_server(watch, &server) =>
                    {
                        let code = match status {
                            McpAuth::NeedsAuth => FailureCode::NeedsAuth,
                            _ => FailureCode::ToolMissing,
                        };
                        failures.push(Failure::new(code, &server, &server));
                    }
                    Event::Completed { text, .. } => {
                        reply = Some(text);
                        return;
                    }
                    Event::Failed {
                        kind: FailureKind::Timeout,
                        message,
                    } => {
                        failures.push(Failure::new(FailureCode::Timeout, "runner", &message));
                        return;
                    }
                    Event::Failed { kind, message } => {
                        let subject = serde_json::to_value(kind)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_owned))
                            .unwrap_or_default();
                        failures.push(Failure::new(FailureCode::Runner, &subject, &message));
                        return;
                    }
                    _ => {}
                }
            }
        })
        .await;
        if collected.is_err() {
            self.host.cancel(&session).await;
            failures.push(Failure::new(
                FailureCode::Timeout,
                "watch",
                &format!("{}s", limit.as_secs()),
            ));
        }
        let _removed = self.host.delete_session(&session);
        let Some(reply) = reply else {
            return Some((None, failures));
        };
        let Some(report) = Report::parse(&reply) else {
            failures.push(Failure::new(FailureCode::Unparsable, "reply", &reply));
            return Some((None, failures));
        };
        failures.extend(report.problems.iter().map(|problem| {
            let code = match problem.kind.as_str() {
                "needs_auth" => FailureCode::NeedsAuth,
                "tool_missing" => FailureCode::ToolMissing,
                _ => FailureCode::Other,
            };
            let subject = problem.source.trim().to_lowercase();
            Failure::new(code, &subject, &problem.detail)
        }));
        let signal = failures
            .iter()
            .filter(|failure| {
                failure.kind == FailureCode::ToolMissing
                    || crate::connectors::reports_missing_tool(&failure.detail)
            })
            .map(|failure| failure.detail.as_str())
            .chain(
                report
                    .items
                    .iter()
                    .map(|item| item.verdict.as_str())
                    .filter(|verdict| crate::connectors::reports_missing_tool(verdict)),
            )
            .collect::<Vec<_>>()
            .join("\n");
        if !signal.is_empty() {
            self.host.connector_signal(channel, &signal).await;
        }
        Some((Some(report), failures))
    }

    async fn apply(
        &self,
        watch: &WatchConfig,
        report: &Report,
        now: i64,
        outcome: &mut RunOutcome,
    ) -> bool {
        let state = self.state(&watch.id);
        let mut reported = BTreeSet::new();
        let mut cut = false;
        for item in &report.items {
            let item = Item {
                key: item.key.trim().to_owned(),
                ..item.clone()
            };
            let settled = state.has_seen(&item.key) && !state.pending.contains_key(&item.key);
            if item.key.is_empty() || settled || reported.contains(&item.key) {
                continue;
            }
            if reported.len() == MAX_ITEMS {
                cut = true;
                break;
            }
            reported.insert(item.key.clone());
            self.apply_item(watch, item, now, outcome).await;
        }
        let notes = report.notes.trim();
        let notes = (!notes.is_empty()).then(|| home_chat::store::truncate(notes, DETAIL_CHARS));
        if let Some(notes) = &notes {
            eprintln!(
                "{}",
                json!({ "event": "watch_notes", "watch": watch.id, "notes": notes })
            );
        }
        self.states
            .change(&watch.id, |state| state.last_notes = notes);
        cut
    }

    async fn apply_item(
        &self,
        watch: &WatchConfig,
        item: Item,
        now: i64,
        outcome: &mut RunOutcome,
    ) {
        let state = self.state(&watch.id);
        if let Some(pending) = state.pending.get(&item.key) {
            let before = state.items.get(&item.key);
            self.apply_pending(watch, item, before, pending.card, now, outcome)
                .await;
            return;
        }
        if state.has_seen(&item.key) {
            return;
        }
        if let Some(tracks) = self.host.tracks.get()
            && tracks.absorb(&watch.session_title, &item).await
        {
            self.states.change(&watch.id, |state| {
                state.mark_seen(&item.key);
                state.remember(item, None);
            });
            outcome.updated += 1;
            return;
        }
        let card = self.deliver(watch, &item, None, None).await;
        self.states.change(&watch.id, |state| {
            state.mark_seen(&item.key);
            if item.status == ItemStatus::Pending {
                state.pending.insert(
                    item.key.clone(),
                    state::Pending {
                        since: now,
                        next_check: followup_due(watch, &item, now),
                        card,
                    },
                );
            }
            state.remember(item, card);
        });
        outcome.delivered += 1;
    }

    async fn apply_pending(
        &self,
        watch: &WatchConfig,
        item: Item,
        before: Option<&Item>,
        head: Option<i64>,
        now: i64,
        outcome: &mut RunOutcome,
    ) {
        if item.status == ItemStatus::Done {
            let card = self
                .deliver(watch, &item, Some(text::DONE_MARK), head)
                .await;
            self.close_card(head, CardState::Done, text::DONE_MARK)
                .await;
            self.states.change(&watch.id, |state| {
                state.pending.remove(&item.key);
                state.update(item, card);
            });
            outcome.updated += 1;
            return;
        }
        let changed = before
            .is_none_or(|before| before.verdict != item.verdict || before.summary != item.summary);
        let card = if watch.telegram_threads && changed {
            self.deliver(watch, &item, Some(text::UPDATED_MARK), head)
                .await
        } else {
            None
        };
        self.states.change(&watch.id, |state| {
            if let Some(pending) = state.pending.get_mut(&item.key) {
                pending.next_check = followup_due(watch, &item, now);
            }
            state.update(item, card);
        });
    }

    async fn expire_stale(&self, watch: &WatchConfig, now: i64, outcome: &mut RunOutcome) {
        let limit = watch.stale_after.millis();
        let state = self.state(&watch.id);
        let stale = state
            .pending
            .iter()
            .filter(|(_, pending)| now.saturating_sub(pending.since) >= limit);
        for (key, pending) in stale {
            let item = state.items.get(key).cloned().unwrap_or_else(|| Item {
                key: key.clone(),
                ..Item::default()
            });
            let card = self
                .deliver(watch, &item, Some(text::STALE_MARK), pending.card)
                .await;
            self.close_card(pending.card, CardState::Expired, text::STALE_MARK)
                .await;
            self.states.change(&watch.id, |state| {
                state.pending.remove(key);
                state.update(item, card);
            });
            outcome.stale += 1;
        }
    }

    async fn close_card(&self, key: Option<i64>, state: CardState, note: &str) {
        let Some(key) = key else {
            return;
        };
        crate::cards::settle(&self.host, &self.chat, self.delivery(), key, |view| {
            view.settled(state, Some(note.to_owned()))
        })
        .await;
    }

    async fn deliver(
        &self,
        watch: &WatchConfig,
        item: &Item,
        mark: Option<&str>,
        reply_to: Option<i64>,
    ) -> Option<i64> {
        let text = card_text(item, mark);
        let chat = self.route(watch);
        if let (true, Some(_), Some(threads), Some((head_chat, head))) = (
            watch.telegram_threads,
            chat,
            self.host.threads.get(),
            reply_to.and_then(|key| crate::cards::remote_of(&self.host, key)),
        ) {
            let card = Card {
                watch: watch.id.clone(),
                key: item.key.clone(),
                view: card_view(item, mark, &[]),
                text: text.clone(),
                actions: Vec::new(),
                reply_to: None,
                chat: None,
            };
            let published = crate::cards::publish_card(
                &self.host,
                &self.chat,
                None,
                &watch.session(),
                &card,
                true,
            )
            .await;
            if threads.comment(head_chat, head, &text).await.is_none() {
                self.mark_undelivered(watch, head_chat);
            }
            return published.key;
        }
        let mut actions: Vec<(String, String)> = watch
            .actions
            .iter()
            .map(|action| (action.id.clone(), action.label.clone()))
            .collect();
        if mark.is_none() && chat.is_none() {
            if item.reply.is_some() {
                actions.extend(reply_buttons());
            }
            if self.host.config.tracks.is_some() {
                actions.push((PROMOTE_ACTION.to_owned(), text::PROMOTE_LABEL.to_owned()));
            }
        }
        let card = Card {
            watch: watch.id.clone(),
            key: item.key.clone(),
            view: card_view(item, mark, &actions),
            text,
            actions,
            reply_to: reply_to.filter(|_| chat.is_none()),
            chat,
        };
        let published = crate::cards::publish_card(
            &self.host,
            &self.chat,
            self.delivery(),
            &watch.session(),
            &card,
            true,
        )
        .await;
        if let (Some(chat), true) = (chat, published.fell_back) {
            self.mark_undelivered(watch, chat);
        }
        published.key
    }

    fn on_card<T>(
        &self,
        message: i64,
        change: impl FnOnce(&WatchConfig, &mut WatchState, &str) -> T,
    ) -> Option<T> {
        let message = message.to_string();
        let (watch, key) = self.configs().into_iter().find_map(|watch| {
            let state = self.state(&watch.id);
            let key = state.cards.get(&message)?.clone();
            state.items.contains_key(&key).then_some((watch, key))
        })?;
        Some(
            self.states
                .change(&watch.id, |state| change(&watch, state, &key)),
        )
    }

    #[must_use]
    pub fn press(&self, message: i64, action: &str) -> Option<Pressed> {
        let closed = || Pressed::Notice(text::CLOSED_REPLY_TEXT.to_owned());
        match action {
            SEND_ACTION => self.on_card(message, |watch, state, key| {
                let reply = state.items.get(key)?.reply.clone()?;
                if !state.closed_replies.insert(key.to_owned()) {
                    return Some(closed());
                }
                Some(Pressed::Turn(WatchTurn {
                    session: watch.session(),
                    label: text::SEND_LABEL_STARTED.to_owned(),
                    text: send_turn_text(&reply),
                    shown: Some(text::SEND_LABEL_STARTED.to_owned()),
                    channel: Some(watch.reply_channel()),
                }))
            })?,
            SKIP_ACTION => self.on_card(message, |_, state, key| {
                state.items.get(key)?.reply.as_ref()?;
                if !state.closed_replies.insert(key.to_owned()) {
                    return Some(closed());
                }
                Some(Pressed::Notice(text::SKIPPED_TEXT.to_owned()))
            })?,
            EDIT_ACTION => self.on_card(message, |_, state, key| {
                state.items.get(key)?.reply.as_ref()?;
                if state.closed_replies.contains(key) {
                    return Some(closed());
                }
                Some(Pressed::Edit)
            })?,
            _ => self.action_turn(message, action).map(Pressed::Turn),
        }
    }

    pub fn reopen_reply(&self, key: i64) -> bool {
        self.on_card(key, |_, state, item| state.closed_replies.remove(item))
            .is_some()
    }

    pub fn begin_edit(&self, card: i64, prompt: i64) -> bool {
        self.on_card(card, |_, state, _| {
            let card = card.to_string();
            state.edits.insert(card.clone(), card.clone());
            state.edits.insert(prompt.to_string(), card);
        })
        .is_some()
    }

    pub async fn replace_draft(&self, message: i64, draft: &str) -> bool {
        let message = message.to_string();
        let found = self
            .configs()
            .iter()
            .find(|watch| self.state(&watch.id).edits.contains_key(&message))
            .and_then(|watch| {
                self.states.change(&watch.id, |state| {
                    let card = state.edits.get(&message)?.clone();
                    state.edits.retain(|_, target| *target != card);
                    card.parse().ok()
                })
            });
        match found {
            Some(card) => self.edit_draft(card, draft).await,
            None => false,
        }
    }

    pub async fn edit_draft(&self, key: i64, draft: &str) -> bool {
        let edited = self.on_card(key, |watch, state, item_key| {
            if state.closed_replies.contains(item_key) {
                return None;
            }
            let item = state.items.get_mut(item_key)?;
            draft.trim().clone_into(&mut item.reply.as_mut()?.draft);
            Some((watch.clone(), item.clone()))
        });
        let Some((watch, item)) = edited.flatten() else {
            return false;
        };
        let shown = self.deliver(&watch, &item, None, Some(key)).await;
        if let Some(shown) = shown {
            self.states.change(&watch.id, |state| {
                state.cards.insert(shown.to_string(), item.key);
            });
        }
        crate::cards::settle(&self.host, &self.chat, self.delivery(), key, |view| {
            view.without(&crate::cards::REPLY_ACTIONS)
                .noted(text::DRAFT_UPDATED_MARK)
        })
        .await;
        true
    }

    async fn escalate(&self, watch: &WatchConfig, failures: &[Failure]) -> BTreeSet<String> {
        let state = self.state(&watch.id);
        let current: BTreeSet<String> = failures
            .iter()
            .map(|failure| failure.signature.clone())
            .collect();
        let mut sent = BTreeSet::new();
        for failure in failures {
            if state.escalated.contains(&failure.signature)
                || !sent.insert(failure.signature.clone())
            {
                continue;
            }
            let message = fill(
                text::FAILURE_TEXT,
                &[
                    ("watch", &watch.session_title),
                    ("kind", failure.kind.label()),
                    ("detail", &failure.detail),
                ],
            );
            eprintln!(
                "{}",
                json!({ "event": "watch_failed", "watch": watch.id, "failure": failure })
            );
            let _posted = self.chat.post(&watch.session(), &message);
            if let Some(delivery) = self.delivery() {
                delivery.escalate(&message).await;
            }
        }
        current
    }

    #[must_use]
    pub fn card(&self, message: i64) -> Option<(WatchConfig, Item)> {
        self.configs().into_iter().find_map(|watch| {
            let state = self.state(&watch.id);
            let key = state.cards.get(&message.to_string())?;
            let item = state.items.get(key)?.clone();
            Some((watch, item))
        })
    }

    #[must_use]
    pub fn action_turn(&self, message: i64, action: &str) -> Option<WatchTurn> {
        let (watch, item) = self.card(message)?;
        let action = watch.action(action)?;
        let channel = watch.action_channel(&action.id);
        let mut text = format!(
            "{}\n\n{}\n{}",
            action.prompt.trim(),
            text::ITEM_HEADER,
            item_context(&item)
        );
        if action.confirm {
            text.push_str("\n\n");
            text.push_str(text::CONFIRM_RULE);
        }
        Some(WatchTurn {
            session: watch.session(),
            label: action.label.clone(),
            text,
            shown: Some(action.label.clone()),
            channel: Some(channel),
        })
    }

    #[must_use]
    pub fn reply_turn(&self, message: i64, owner_text: &str) -> Option<WatchTurn> {
        let (watch, item) = self.card(message)?;
        Some(WatchTurn {
            session: watch.session(),
            label: String::new(),
            text: format!(
                "{}\n{}\n\n{} {owner_text}",
                text::ITEM_HEADER,
                item_context(&item),
                text::OWNER_HEADER
            ),
            shown: Some(owner_text.to_owned()),
            channel: Some(watch.channel_name()),
        })
    }

    #[must_use]
    pub fn statuses(&self) -> Vec<WatchStatus> {
        let now = (self.clock)();
        self.configs()
            .iter()
            .map(|watch| {
                let state = self.state(&watch.id);
                WatchStatus {
                    id: watch.id.clone(),
                    title: watch.session_title.clone(),
                    runs: state.runs,
                    running: self.is_running(&watch.id),
                    last_run: state.last_run.and_then(rfc3339),
                    last_success: state.last_success.and_then(rfc3339),
                    last_error: state.last_error.clone(),
                    next_run: rfc3339(next_wake(watch, &state, now)),
                    sleep_until: state
                        .sleep_until
                        .filter(|until| *until > now)
                        .and_then(rfc3339),
                    pending: state.pending.len(),
                    session: watch.session(),
                    last_notes: state.last_notes.clone(),
                    telegram_chat: watch.telegram_chat.as_ref().map(|target| {
                        self.chat_status(&watch.id)
                            .filter(|status| status.chat == target.label())
                            .unwrap_or_else(|| ChatStatus {
                                chat: target.label(),
                                resolved: target.id(),
                                ok: false,
                                error: Some(text::CHAT_UNCHECKED_TEXT.to_owned()),
                            })
                    }),
                    telegram_threads: self
                        .route(watch)
                        .filter(|_| watch.telegram_threads)
                        .and_then(|chat| self.host.threads.get()?.linked(chat)),
                }
            })
            .collect()
    }

    #[must_use]
    pub fn status(&self) -> Value {
        json!(self.statuses())
    }

    pub fn spawn(self: &Arc<Self>, stop: &CancellationToken) {
        for watch in &self.configs() {
            tokio::spawn(Arc::clone(self).schedule(watch.id.clone(), stop.clone()));
        }
    }

    async fn schedule(self: Arc<Self>, id: String, stop: CancellationToken) {
        let mut earliest = (self.clock)().saturating_add(STARTUP_DELAY_MS);
        loop {
            let reloaded = self.reloaded.notified();
            let Some(watch) = self.config(&id) else {
                return;
            };
            let now = (self.clock)();
            let next = next_wake(&watch, &self.state(&id), now).max(earliest);
            let wait = u64::try_from(next.saturating_sub(now)).unwrap_or_default();
            tokio::select! {
                () = stop.cancelled() => return,
                () = reloaded => continue,
                () = tokio::time::sleep(Duration::from_millis(wait)) => {}
            }
            if matches!(self.run_scheduled(&id).await, Err(RunError::Busy)) {
                earliest = (self.clock)()
                    .saturating_add(i64::try_from(BUSY_PAUSE.as_millis()).unwrap_or(i64::MAX));
            }
        }
    }
}
