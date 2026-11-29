mod config;
pub mod schedule;
mod state;
pub mod text;

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use home_chat::{Chat, SystemSession};
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub use config::{
    CHANNEL_PREFIX, Followup, SESSION_PREFIX, WatchAction, WatchConfig, install_channels, validate,
};
pub use state::{Item, ItemStatus, Link, Report, WatchState};

use crate::host::Host;
use crate::runner::{BoxFuture, Event, FailureKind, McpAuth, TurnInput};
use crate::telegram::fill;

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

const RUN_SOURCE: &str = "watch";
const STATE_DIR: &str = "watches";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(900);
const STARTUP_DELAY_MS: i64 = 30_000;
const BUSY_PAUSE: Duration = Duration::from_secs(5);
const MAX_ITEMS: usize = 50;
const SEEN_IN_PROMPT: usize = 300;
const CARD_CHARS: usize = 3800;
const DETAIL_CHARS: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    Runner,
    Timeout,
    Unparsable,
    NeedsAuth,
    ToolMissing,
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
}

pub trait Delivery: Send + Sync {
    fn card<'a>(&'a self, card: &'a Card) -> BoxFuture<'a, Option<i64>>;

    fn escalate<'a>(&'a self, text: &'a str) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchTurn {
    pub session: String,
    pub label: String,
    pub text: String,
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
    pub pending: usize,
}

pub struct Watches {
    host: Arc<Host>,
    chat: Arc<Chat>,
    configs: Vec<WatchConfig>,
    dir: PathBuf,
    clock: Clock,
    delivery: Mutex<Option<Arc<dyn Delivery>>>,
    running: Arc<Mutex<HashSet<String>>>,
}

struct Running {
    set: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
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

#[must_use]
pub fn card_text(item: &Item, mark: Option<&str>) -> String {
    let mut lines: Vec<String> = mark.map(str::to_owned).into_iter().collect();
    let title = if item.title.trim().is_empty() {
        item.key.as_str()
    } else {
        item.title.trim()
    };
    lines.push(title.to_owned());
    if !item.verdict.trim().is_empty() {
        lines.push(item.verdict.trim().to_owned());
    }
    if !item.summary.trim().is_empty() {
        lines.push(String::new());
        lines.push(item.summary.trim().to_owned());
    }
    let links: Vec<String> = item
        .links
        .iter()
        .filter(|link| !link.url.trim().is_empty())
        .map(|link| match link.label.trim() {
            "" => link.url.trim().to_owned(),
            label => format!("{label}: {}", link.url.trim()),
        })
        .collect();
    if !links.is_empty() {
        lines.push(String::new());
        lines.extend(links);
    }
    home_chat::store::truncate(&lines.join("\n"), CARD_CHARS)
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
        for watch in &configs {
            let session = SystemSession {
                id: watch.session(),
                title: watch.session_title.clone(),
            };
            chat.ensure_system_session(&session, home_chat::model::SessionKind::Watch)
                .map_err(|key| anyhow::anyhow!("watch {}: {}", watch.id, key.as_str()))?;
        }
        Ok(Arc::new(Self {
            host,
            chat,
            configs,
            dir,
            clock,
            delivery: Mutex::new(None),
            running: Arc::default(),
        }))
    }

    pub fn set_delivery(&self, delivery: Arc<dyn Delivery>) {
        *self.delivery.lock().unwrap_or_else(PoisonError::into_inner) = Some(delivery);
    }

    fn delivery(&self) -> Option<Arc<dyn Delivery>> {
        self.delivery
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn configs(&self) -> &[WatchConfig] {
        &self.configs
    }

    #[must_use]
    pub fn config(&self, id: &str) -> Option<&WatchConfig> {
        self.configs.iter().find(|watch| watch.id == id)
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    #[must_use]
    pub fn state(&self, id: &str) -> WatchState {
        WatchState::load(&self.path(id))
    }

    fn save(&self, id: &str, state: &WatchState) {
        if let Err(error) = state.save(&self.path(id)) {
            eprintln!(
                "{}",
                json!({ "event": "watch_state_not_saved", "watch": id, "error": error.to_string() })
            );
        }
    }

    fn begin(&self, id: &str) -> Option<Running> {
        let inserted = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned());
        inserted.then(|| Running {
            set: Arc::clone(&self.running),
            id: id.to_owned(),
        })
    }

    fn is_running(&self, id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
    }

    pub async fn run_now(&self, id: &str) -> Result<RunOutcome, RunError> {
        let watch = self.config(id).ok_or(RunError::Unknown)?.clone();
        let _running = self.begin(id).ok_or(RunError::Busy)?;
        let mut state = self.state(id);
        let now = (self.clock)();
        let mut outcome = RunOutcome::default();
        self.expire_stale(&watch, &mut state, now, &mut outcome)
            .await;
        let due: Vec<String> = if watch.followup.is_some() {
            state
                .pending
                .iter()
                .filter(|(_, pending)| pending.next_check <= now)
                .map(|(key, _)| key.clone())
                .collect()
        } else {
            Vec::new()
        };
        let prompt = Self::prompt(&watch, &state, &due, now);
        let (report, mut failures) = self.ask(&watch, state.runs, prompt).await;
        if let Some(report) = report {
            self.apply(&watch, &mut state, report, now, &mut outcome, &mut failures)
                .await;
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
        self.escalate(&watch, &mut state, &failures).await;
        state.runs += 1;
        state.last_run = Some(now);
        state.last_error = failures
            .first()
            .map(|failure| format!("{}: {}", failure.kind.label(), failure.detail));
        if failures.is_empty() {
            state.last_success = Some(now);
        }
        outcome.pending = state.pending.len();
        outcome.failures = failures;
        self.save(id, &state);
        Ok(outcome)
    }

    fn prompt(watch: &WatchConfig, state: &WatchState, due: &[String], now: i64) -> String {
        let mut parts = vec![
            watch.prompt.trim().to_owned(),
            format!("{} {}", text::NOW_HEADER, rfc3339(now).unwrap_or_default()),
        ];
        let seen: Vec<&str> = state
            .seen
            .iter()
            .rev()
            .take(SEEN_IN_PROMPT)
            .map(String::as_str)
            .collect();
        if !seen.is_empty() {
            parts.push(format!("{}\n{}", text::SEEN_HEADER, seen.join("\n")));
        }
        if !state.pending.is_empty() {
            let pending: Vec<Value> = state
                .pending
                .keys()
                .map(|key| {
                    state
                        .items
                        .get(key)
                        .map_or_else(|| json!({ "key": key }), |item| json!(item))
                })
                .collect();
            parts.push(format!(
                "{}\n{}",
                text::PENDING_HEADER,
                Value::Array(pending)
            ));
        }
        if let (Some(followup), false) = (&watch.followup, due.is_empty()) {
            parts.push(format!(
                "{}\n{}\n{}",
                text::FOLLOWUP_HEADER,
                due.join("\n"),
                followup.prompt.trim()
            ));
        }
        parts.push(text::RESULT_CONTRACT.to_owned());
        parts.join("\n\n")
    }

    async fn ask(
        &self,
        watch: &WatchConfig,
        run: u64,
        prompt: String,
    ) -> (Option<Report>, Vec<Failure>) {
        let session = format!("{}-run-{run}", watch.session());
        let _created = self.host.store.create(&session, RUN_SOURCE, None);
        let content = Value::String(prompt.clone());
        let started = self
            .host
            .turn(
                &session,
                &watch.channel_name(),
                TurnInput::text(prompt),
                &content,
            )
            .await;
        let mut events = match started {
            Ok(events) => events,
            Err(error) => {
                let _removed = self.host.store.delete(&session);
                return (
                    None,
                    vec![Failure::new(
                        FailureCode::Runner,
                        "start",
                        &error.to_string(),
                    )],
                );
            }
        };
        let limit = watch
            .timeout
            .map_or(DEFAULT_TIMEOUT, |span| Duration::from_secs(span.0));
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
        let _removed = self.host.store.delete(&session);
        let Some(reply) = reply else {
            return (None, failures);
        };
        let Some(report) = Report::parse(&reply) else {
            failures.push(Failure::new(FailureCode::Unparsable, "reply", &reply));
            return (None, failures);
        };
        failures.extend(report.problems.iter().map(|problem| {
            let code = match problem.kind.as_str() {
                "needs_auth" => FailureCode::NeedsAuth,
                "tool_missing" => FailureCode::ToolMissing,
                _ => FailureCode::Other,
            };
            let subject = home_chat::store::truncate(problem.detail.trim(), 80);
            Failure::new(code, &subject, &problem.detail)
        }));
        (Some(report), failures)
    }

    async fn apply(
        &self,
        watch: &WatchConfig,
        state: &mut WatchState,
        report: Report,
        now: i64,
        outcome: &mut RunOutcome,
        failures: &mut Vec<Failure>,
    ) {
        let followup_after = watch.followup.as_ref().map(|followup| followup.after);
        let due_of = |item: &Item| {
            item.followup_due
                .as_deref()
                .and_then(|due| due.parse::<jiff::Timestamp>().ok())
                .map(jiff::Timestamp::as_millisecond)
                .or_else(|| followup_after.map(|after| now.saturating_add(after.millis())))
                .unwrap_or(now)
        };
        let mut reported = BTreeSet::new();
        for mut item in report.items.into_iter().take(MAX_ITEMS) {
            item.key = item.key.trim().to_owned();
            if item.key.is_empty() || !reported.insert(item.key.clone()) {
                continue;
            }
            if let Some(mut pending) = state.pending.get(&item.key).cloned() {
                if item.status == ItemStatus::Done {
                    self.deliver(watch, &item, Some(text::DONE_MARK), pending.card)
                        .await;
                    state.pending.remove(&item.key);
                    state.remember(item, None);
                    outcome.updated += 1;
                } else {
                    pending.next_check = due_of(&item);
                    state.pending.insert(item.key.clone(), pending);
                    state.remember(item, None);
                }
                continue;
            }
            if state.has_seen(&item.key) {
                continue;
            }
            let card = self.deliver(watch, &item, None, None).await;
            state.mark_seen(&item.key);
            if item.status == ItemStatus::Pending {
                state.pending.insert(
                    item.key.clone(),
                    state::Pending {
                        since: now,
                        next_check: due_of(&item),
                        card,
                    },
                );
            }
            state.remember(item, card);
            outcome.delivered += 1;
        }
        if !report.notes.trim().is_empty() {
            let notes = format!("{}\n{}", text::NOTES_LABEL, report.notes.trim());
            if self.chat.post(&watch.session(), &notes).is_err() {
                failures.push(Failure::new(
                    FailureCode::Other,
                    "chat",
                    "chat storage failed",
                ));
            }
        }
    }

    async fn expire_stale(
        &self,
        watch: &WatchConfig,
        state: &mut WatchState,
        now: i64,
        outcome: &mut RunOutcome,
    ) {
        let limit = watch.stale_after.millis();
        let stale: Vec<(String, state::Pending)> = state
            .pending
            .iter()
            .filter(|(_, pending)| now.saturating_sub(pending.since) >= limit)
            .map(|(key, pending)| (key.clone(), pending.clone()))
            .collect();
        for (key, pending) in stale {
            let item = state.items.get(&key).cloned().unwrap_or_else(|| Item {
                key: key.clone(),
                ..Item::default()
            });
            self.deliver(watch, &item, Some(text::STALE_MARK), pending.card)
                .await;
            state.pending.remove(&key);
            outcome.stale += 1;
        }
    }

    async fn deliver(
        &self,
        watch: &WatchConfig,
        item: &Item,
        mark: Option<&str>,
        reply_to: Option<i64>,
    ) -> Option<i64> {
        let text = card_text(item, mark);
        if let Err(key) = self.chat.post(&watch.session(), &text) {
            eprintln!(
                "{}",
                json!({ "event": "watch_card_not_stored", "watch": watch.id, "error": key.as_str() })
            );
        }
        let delivery = self.delivery()?;
        let card = Card {
            watch: watch.id.clone(),
            key: item.key.clone(),
            text,
            actions: watch
                .actions
                .iter()
                .map(|action| (action.id.clone(), action.label.clone()))
                .collect(),
            reply_to,
        };
        delivery.card(&card).await
    }

    async fn escalate(&self, watch: &WatchConfig, state: &mut WatchState, failures: &[Failure]) {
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
        state.escalated = current;
    }

    #[must_use]
    pub fn card(&self, message: i64) -> Option<(WatchConfig, Item)> {
        self.configs.iter().find_map(|watch| {
            let state = self.state(&watch.id);
            let key = state.cards.get(&message.to_string())?;
            let item = state.items.get(key)?.clone();
            Some((watch.clone(), item))
        })
    }

    #[must_use]
    pub fn action_turn(&self, message: i64, action: &str) -> Option<WatchTurn> {
        let (watch, item) = self.card(message)?;
        let action = watch.action(action)?;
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
        })
    }

    #[must_use]
    pub fn statuses(&self) -> Vec<WatchStatus> {
        let now = (self.clock)();
        self.configs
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
                    next_run: rfc3339(watch.schedule.next(state.last_run, now, &watch.zone())),
                    pending: state.pending.len(),
                }
            })
            .collect()
    }

    #[must_use]
    pub fn status(&self) -> Value {
        json!(self.statuses())
    }

    pub fn spawn(self: &Arc<Self>, stop: &CancellationToken) {
        for watch in &self.configs {
            tokio::spawn(Arc::clone(self).schedule(watch.id.clone(), stop.clone()));
        }
    }

    async fn schedule(self: Arc<Self>, id: String, stop: CancellationToken) {
        let Some(watch) = self.config(&id).cloned() else {
            return;
        };
        let zone = watch.zone();
        let mut earliest = (self.clock)().saturating_add(STARTUP_DELAY_MS);
        loop {
            let now = (self.clock)();
            let next = watch
                .schedule
                .next(self.state(&id).last_run, now, &zone)
                .max(earliest);
            let wait = u64::try_from(next.saturating_sub(now)).unwrap_or_default();
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_millis(wait)) => {}
            }
            if matches!(self.run_now(&id).await, Err(RunError::Busy)) {
                earliest = (self.clock)()
                    .saturating_add(i64::try_from(BUSY_PAUSE.as_millis()).unwrap_or(i64::MAX));
            }
        }
    }
}
