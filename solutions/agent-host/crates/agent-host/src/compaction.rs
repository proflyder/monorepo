use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::config::{InstanceConfig, RunnerConfig};
use crate::host::{Host, HostError};
use crate::runner::Usage;
use crate::store::{SessionRow, Store, StoreError};
use crate::watch::schedule::Span;

const DEFAULT_INTERVAL: Span = Span(15 * 60);
const DEFAULT_IDLE: Span = Span(15 * 60);
const DEFAULT_THRESHOLD: f64 = 0.30;
const ALL_SESSIONS: i64 = i64::MAX;
const TOKENS_KEY: &str = "compaction.context";
const WINDOW_KEY: &str = "compaction.window";
const MODEL_KEY: &str = "compaction.model";
const MODEL_WINDOW_KEY: &str = "compaction.model_window";
pub const SESSION_KEYS: [&str; 3] = [TOKENS_KEY, WINDOW_KEY, MODEL_KEY];
const MAX_RETRY_S: f64 = 24.0 * 3600.0;
const MAX_DOUBLINGS: i32 = 16;

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct CompactionConfig {
    pub enabled: bool,
    pub interval: Span,
    pub idle: Span,
    pub threshold: f64,
    pub context_window: Option<u64>,
    pub session_files: Option<PathBuf>,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval: DEFAULT_INTERVAL,
            idle: DEFAULT_IDLE,
            threshold: DEFAULT_THRESHOLD,
            context_window: None,
            session_files: None,
        }
    }
}

impl CompactionConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.threshold > 0.0 && self.threshold <= 1.0) {
            return Err("compaction.threshold must be in (0, 1]".into());
        }
        if self.context_window == Some(0) {
            return Err("compaction.context_window must be positive".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ContextUsage {
    pub tokens: u64,
    pub window: Option<u64>,
    pub model: Option<String>,
}

impl From<&Usage> for ContextUsage {
    fn from(usage: &Usage) -> Self {
        Self {
            tokens: usage.context_tokens(),
            window: usage.context_window.map(std::num::NonZeroU64::get),
            model: usage.model.as_deref().map(str::to_owned),
        }
    }
}

fn key(prefix: &str, name: &str) -> String {
    format!("{prefix}.{name}")
}

fn setting(store: &Store, key: &str) -> Option<String> {
    store.setting(key).ok().flatten()
}

#[must_use]
pub fn stored_context(store: &Store, session: &str) -> Option<ContextUsage> {
    let tokens = setting(store, &key(TOKENS_KEY, session))?.parse().ok()?;
    Some(ContextUsage {
        tokens,
        window: setting(store, &key(WINDOW_KEY, session)).and_then(|raw| raw.parse().ok()),
        model: setting(store, &key(MODEL_KEY, session)),
    })
}

pub fn record_context(
    store: &Store,
    session: &str,
    usage: &ContextUsage,
) -> Result<(), StoreError> {
    store.set_setting(&key(TOKENS_KEY, session), &usage.tokens.to_string())?;
    if let Some(model) = &usage.model {
        store.set_setting(&key(MODEL_KEY, session), model)?;
    }
    if let Some(window) = usage.window {
        store.set_setting(&key(WINDOW_KEY, session), &window.to_string())?;
        if let Some(model) = &usage.model {
            store.set_setting(&key(MODEL_WINDOW_KEY, model), &window.to_string())?;
        }
    }
    Ok(())
}

pub fn reset_context(store: &Store, session: &str) -> Result<(), StoreError> {
    store.set_setting(&key(TOKENS_KEY, session), "0")
}

#[must_use]
pub fn model_window(store: &Store, model: &str) -> Option<u64> {
    setting(store, &key(MODEL_WINDOW_KEY, model)).and_then(|raw| raw.parse().ok())
}

pub fn last_matching_line<T>(path: &Path, extract: impl Fn(&Value) -> Option<T>) -> Option<T> {
    let file = std::fs::File::open(path).ok()?;
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter_map(|line| extract(&line))
        .last()
}

#[derive(Clone, Debug)]
pub enum SessionFiles {
    Stream(PathBuf),
    Rpc(PathBuf),
}

impl SessionFiles {
    #[must_use]
    pub fn from_config(config: &InstanceConfig) -> Option<Self> {
        let (guarantees, process) = match &config.runner {
            RunnerConfig::Fake => return None,
            RunnerConfig::CliStream(runner) => (&runner.guarantees, &runner.process),
            RunnerConfig::CliRpc(runner) => (&runner.guarantees, &runner.process),
        };
        let root = config.compaction.session_files.clone().or_else(|| {
            process
                .env
                .get(&guarantees.config_dir_env)
                .map(PathBuf::from)
        })?;
        Some(match &config.runner {
            RunnerConfig::CliRpc(_) => Self::Rpc(root),
            RunnerConfig::CliStream(_) | RunnerConfig::Fake => Self::Stream(root),
        })
    }

    #[must_use]
    pub fn read(&self, native_id: &str) -> Option<ContextUsage> {
        match self {
            Self::Stream(root) => crate::cli_stream::session_files::read(root, native_id),
            Self::Rpc(root) => crate::cli_rpc::session_files::read(root, native_id),
        }
    }

    #[must_use]
    pub fn model_window(&self, model: &str) -> Option<u64> {
        match self {
            Self::Stream(_) => None,
            Self::Rpc(root) => crate::cli_rpc::session_files::catalog_window(root, model),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Busy,
    Recent,
    NoUsage,
    WindowUnknown,
    BelowThreshold,
    WouldCompact,
    Postponed,
    Compacted,
    NotEstablished,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Assessment {
    pub session: String,
    pub tokens: Option<u64>,
    pub window: Option<u64>,
    pub model: Option<String>,
    pub used: Option<f64>,
    pub decision: Decision,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Default)]
struct Status {
    sweeps: u64,
    compacted: u64,
    failed: u64,
    backfilled: u64,
    window_unknown: u64,
    last_sweep: Option<f64>,
    last_compaction: Option<f64>,
    last_error: Option<String>,
}

pub struct Compactor {
    host: Arc<Host>,
    config: CompactionConfig,
    files: Option<SessionFiles>,
    status: Mutex<Status>,
    retries: Mutex<BTreeMap<String, Retry>>,
}

#[derive(Clone, Copy)]
struct Retry {
    failures: i32,
    not_before: f64,
}

impl Compactor {
    #[must_use]
    pub fn new(host: Arc<Host>) -> Arc<Self> {
        let files = SessionFiles::from_config(&host.config);
        Self::with_files(host, files)
    }

    #[must_use]
    pub fn with_files(host: Arc<Host>, files: Option<SessionFiles>) -> Arc<Self> {
        let config = host.config.compaction.clone();
        Arc::new(Self {
            host,
            config,
            files,
            status: Mutex::default(),
            retries: Mutex::default(),
        })
    }

    pub fn spawn(self: &Arc<Self>, stop: &CancellationToken) {
        if !self.config.enabled {
            return;
        }
        let compactor = Arc::clone(self);
        let stop = stop.clone();
        tokio::spawn(async move {
            compactor.backfill();
            let period = Duration::from_secs(compactor.config.interval.0);
            loop {
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(period) => {}
                }
                compactor.sweep(crate::store::now()).await;
            }
        });
    }

    fn sessions(&self) -> Vec<SessionRow> {
        self.host
            .store
            .list(None, ALL_SESSIONS, 0)
            .unwrap_or_else(|error| {
                eprintln!("agent-host: compaction cannot list sessions: {error}");
                Vec::new()
            })
    }

    pub fn backfill(&self) -> usize {
        let Some(files) = &self.files else {
            return 0;
        };
        let mut filled = 0;
        for row in self.sessions() {
            let stored = self.host.context(&row.id);
            if stored
                .as_ref()
                .is_some_and(|usage| self.window(usage).is_some())
            {
                continue;
            }
            let Ok(Some(handle)) = self.host.store.handle(&row.id) else {
                continue;
            };
            let native = handle
                .native_id
                .unwrap_or_else(|| handle.id.as_str().to_owned());
            let Some(found) = files.read(&native) else {
                continue;
            };
            let usage = match &stored {
                Some(stored) => ContextUsage {
                    tokens: stored.tokens,
                    window: stored.window.or(found.window),
                    model: stored.model.clone().or(found.model),
                },
                None => found,
            };
            if stored.as_ref() == Some(&usage) {
                continue;
            }
            if record_context(&self.host.store, &row.id, &usage).is_ok() {
                filled += 1;
            }
        }
        if filled > 0 {
            eprintln!("agent-host: compaction backfilled context usage of {filled} sessions");
            self.lock().backfilled += filled as u64;
        }
        filled
    }

    fn window(&self, usage: &ContextUsage) -> Option<u64> {
        self.config.context_window.or(usage.window).or_else(|| {
            usage.model.as_deref().and_then(|model| {
                model_window(&self.host.store, model).or_else(|| {
                    self.files
                        .as_ref()
                        .and_then(|files| files.model_window(model))
                })
            })
        })
    }

    #[must_use]
    pub fn assess(&self, row: &SessionRow, now: f64) -> Assessment {
        let usage = self.host.context(&row.id);
        let window = usage.as_ref().and_then(|usage| self.window(usage));
        let tokens = usage.as_ref().map(|usage| usage.tokens);
        let used = tokens
            .zip(window)
            .map(|(tokens, window)| tokens as f64 / window as f64);
        let decision = if self.host.is_active(&row.id) {
            Decision::Busy
        } else if now - row.last_active < self.config.idle.0 as f64 {
            Decision::Recent
        } else if tokens.is_none() {
            Decision::NoUsage
        } else if let Some(used) = used {
            if used <= self.config.threshold {
                Decision::BelowThreshold
            } else if self.postponed(&row.id, now) {
                Decision::Postponed
            } else {
                Decision::WouldCompact
            }
        } else {
            Decision::WindowUnknown
        };
        Assessment {
            session: row.id.clone(),
            tokens,
            window,
            model: usage.and_then(|usage| usage.model),
            used,
            decision,
            error: None,
        }
    }

    pub async fn run(&self, now: f64, dry_run: bool) -> Vec<Assessment> {
        self.backfill();
        let mut assessments = Vec::new();
        let rows = self.sessions();
        self.retries()
            .retain(|session, _| rows.iter().any(|row| row.id == *session));
        for row in rows {
            let mut assessment = self.assess(&row, now);
            if assessment.decision == Decision::WindowUnknown {
                eprintln!(
                    "agent-host: compaction skips session {}: context window unknown",
                    row.id
                );
                self.lock().window_unknown += 1;
            }
            if assessment.decision == Decision::WouldCompact && !dry_run {
                self.compact(&mut assessment, now).await;
            }
            assessments.push(assessment);
        }
        if !dry_run {
            let mut status = self.lock();
            status.sweeps += 1;
            status.last_sweep = Some(now);
        }
        assessments
    }

    async fn compact(&self, assessment: &mut Assessment, now: f64) {
        let session = assessment.session.clone();
        match self.host.compact(&session).await {
            Ok(true) => {
                assessment.decision = Decision::Compacted;
                self.retries().remove(&session);
                eprintln!(
                    "agent-host: compacted idle session {session} at {} of {} context tokens",
                    assessment.tokens.unwrap_or_default(),
                    assessment.window.unwrap_or_default()
                );
                let mut status = self.lock();
                status.compacted += 1;
                status.last_compaction = Some(now);
            }
            Ok(false) => assessment.decision = Decision::NotEstablished,
            Err(HostError::Busy(_)) => assessment.decision = Decision::Busy,
            Err(error) => {
                eprintln!("agent-host: compaction of session {session} failed: {error}");
                assessment.decision = Decision::Failed;
                self.postpone(&session, now);
                assessment.error = Some(error.to_string());
                let mut status = self.lock();
                status.failed += 1;
                status.last_error = Some(error.to_string());
            }
        }
    }

    pub async fn sweep(&self, now: f64) -> usize {
        self.run(now, false)
            .await
            .iter()
            .filter(|assessment| assessment.decision == Decision::Compacted)
            .count()
    }

    fn retries(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Retry>> {
        self.retries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn postponed(&self, session: &str, now: f64) -> bool {
        self.retries()
            .get(session)
            .is_some_and(|retry| now < retry.not_before)
    }

    fn postpone(&self, session: &str, now: f64) {
        let failures = self
            .retries()
            .get(session)
            .map_or(1, |retry| (retry.failures + 1).min(MAX_DOUBLINGS));
        let delay = (self.config.interval.0 as f64 * 2f64.powi(failures)).min(MAX_RETRY_S);
        self.retries().insert(
            session.to_owned(),
            Retry {
                failures,
                not_before: now + delay,
            },
        );
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let status = self.lock();
        json!({
            "enabled": self.config.enabled,
            "interval_s": self.config.interval.0,
            "idle_s": self.config.idle.0,
            "threshold": self.config.threshold,
            "context_window_override": self.config.context_window,
            "session_files": self.files.is_some(),
            "sweeps": status.sweeps,
            "compacted": status.compacted,
            "failed": status.failed,
            "backfilled": status.backfilled,
            "window_unknown": status.window_unknown,
            "last_sweep": status.last_sweep,
            "last_compaction": status.last_compaction,
            "last_error": status.last_error,
        })
    }
}

#[must_use]
pub fn render(assessments: &[Assessment]) -> String {
    let mut out = String::from("session\ttokens\twindow\tused\tmodel\tdecision\n");
    let unknown = || "-".to_owned();
    for item in assessments {
        let line = format!(
            "{}\t{}\t{}\t{}\t{}\t{}{}\n",
            item.session,
            item.tokens
                .map_or_else(unknown, |tokens| tokens.to_string()),
            item.window
                .map_or_else(unknown, |window| window.to_string()),
            item.used
                .map_or_else(unknown, |used| format!("{:.0}%", used * 100.0)),
            item.model.clone().unwrap_or_else(unknown),
            serde_json::to_value(item.decision)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default(),
            item.error
                .as_ref()
                .map_or_else(String::new, |error| format!(": {error}")),
        );
        out.push_str(&line);
    }
    out
}
