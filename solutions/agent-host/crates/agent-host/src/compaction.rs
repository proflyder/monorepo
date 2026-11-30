use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::host::{Host, HostError};
use crate::watch::schedule::Span;

const DEFAULT_INTERVAL: Span = Span(15 * 60);
const DEFAULT_IDLE: Span = Span(15 * 60);
const DEFAULT_THRESHOLD: f64 = 0.30;
const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;
const ALL_SESSIONS: i64 = i64::MAX;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default)]
pub struct CompactionConfig {
    pub enabled: bool,
    pub interval: Span,
    pub idle: Span,
    pub threshold: f64,
    pub context_window: u64,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interval: DEFAULT_INTERVAL,
            idle: DEFAULT_IDLE,
            threshold: DEFAULT_THRESHOLD,
            context_window: DEFAULT_CONTEXT_WINDOW,
        }
    }
}

impl CompactionConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(self.threshold > 0.0 && self.threshold <= 1.0) {
            return Err("compaction.threshold must be in (0, 1]".into());
        }
        if self.context_window == 0 {
            return Err("compaction.context_window must be positive".into());
        }
        Ok(())
    }

    #[must_use]
    pub fn above_threshold(&self, context_tokens: u64) -> bool {
        let used = context_tokens as f64 / self.context_window as f64;
        used > self.threshold
    }
}

#[derive(Default)]
struct Status {
    sweeps: u64,
    compacted: u64,
    failed: u64,
    last_sweep: Option<f64>,
    last_compaction: Option<f64>,
    last_error: Option<String>,
}

pub struct Compactor {
    host: Arc<Host>,
    config: CompactionConfig,
    status: Mutex<Status>,
}

impl Compactor {
    #[must_use]
    pub fn new(host: Arc<Host>) -> Arc<Self> {
        let config = host.config.compaction;
        Arc::new(Self {
            host,
            config,
            status: Mutex::default(),
        })
    }

    pub fn spawn(self: &Arc<Self>, stop: &CancellationToken) {
        if !self.config.enabled {
            return;
        }
        let compactor = Arc::clone(self);
        let stop = stop.clone();
        tokio::spawn(async move {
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

    pub async fn sweep(&self, now: f64) -> usize {
        let idle_seconds = self.config.idle.0 as f64;
        let rows = match self.host.store.list(None, ALL_SESSIONS, 0) {
            Ok(rows) => rows,
            Err(error) => {
                eprintln!("agent-host: compaction sweep cannot list sessions: {error}");
                return 0;
            }
        };
        let mut compacted = 0;
        for row in rows {
            if self.host.is_active(&row.id) || now - row.last_active < idle_seconds {
                continue;
            }
            let tokens = self.host.context_tokens(&row.id);
            if !self.config.above_threshold(tokens) {
                continue;
            }
            match self.host.compact(&row.id).await {
                Ok(true) => {
                    compacted += 1;
                    eprintln!(
                        "agent-host: compacted idle session {} at {tokens} context tokens",
                        row.id
                    );
                    let mut status = self.lock();
                    status.compacted += 1;
                    status.last_compaction = Some(now);
                }
                Ok(false) | Err(HostError::Busy(_)) => {}
                Err(error) => {
                    eprintln!(
                        "agent-host: compaction of session {} failed: {error}",
                        row.id
                    );
                    let mut status = self.lock();
                    status.failed += 1;
                    status.last_error = Some(error.to_string());
                }
            }
        }
        let mut status = self.lock();
        status.sweeps += 1;
        status.last_sweep = Some(now);
        compacted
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
            "context_window": self.config.context_window,
            "sweeps": status.sweeps,
            "compacted": status.compacted,
            "failed": status.failed,
            "last_sweep": status.last_sweep,
            "last_compaction": status.last_compaction,
            "last_error": status.last_error,
        })
    }
}
