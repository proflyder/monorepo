use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::watch;

use crate::agent::{self, Agent, AgentError};
use crate::config::Mode;
use crate::ha::{HaApi, HaError};
use crate::manifest::{Plan, ReloadCheck, VerifyKind};
use crate::metrics::{ApplyResult, Metrics};
use crate::protocol::{
    AgentHash, DesiredFile, OLDEST_PROTOCOL_VERSION, PENDING_PROTOCOL_VERSION, PROTOCOL_VERSION,
    Pending,
};

pub const BACKOFF_BASE: Duration = Duration::from_secs(5 * 60);
pub const BACKOFF_CAP: Duration = Duration::from_secs(6 * 60 * 60);
pub const RESTART_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const RESTART_DOWN_TIMEOUT: Duration = Duration::from_secs(90);
pub const RESTART_POLL: Duration = Duration::from_secs(5);
pub const RELOAD_ATTEMPTS: u32 = 3;
pub const RELOAD_RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct Backoff {
    digest: Option<String>,
    failures: u32,
    retry_after: Option<Instant>,
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

impl Backoff {
    #[must_use]
    pub fn new() -> Self {
        Self {
            digest: None,
            failures: 0,
            retry_after: None,
        }
    }

    #[must_use]
    pub fn delay(failures: u32) -> Duration {
        let shift = failures.saturating_sub(1).min(16);
        let factor = 1u32 << shift;
        BACKOFF_BASE.saturating_mul(factor).min(BACKOFF_CAP)
    }

    #[must_use]
    pub fn allows(&self, digest: &str, now: Instant) -> bool {
        if self.digest.as_deref() != Some(digest) {
            return true;
        }
        self.retry_after
            .is_none_or(|retry_after| now >= retry_after)
    }

    pub fn record_failure(&mut self, digest: &str, now: Instant) {
        if self.digest.as_deref() == Some(digest) {
            self.failures = self.failures.saturating_add(1);
        } else {
            self.digest = Some(digest.to_owned());
            self.failures = 1;
        }
        self.retry_after = Some(now + Self::delay(self.failures));
    }

    pub fn reset(&mut self) {
        self.digest = None;
        self.failures = 0;
        self.retry_after = None;
    }

    #[must_use]
    pub fn failures(&self) -> u32 {
        self.failures
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    Observed,
    Applied,
    Deferred,
    Restarted,
    RolledBack,
    Failed,
    Backoff,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleReport {
    pub outcome: Outcome,
    pub drift: usize,
}

impl CycleReport {
    fn new(outcome: Outcome, drift: usize) -> Self {
        Self { outcome, drift }
    }
}

#[derive(Debug)]
enum Stop {
    Deferred,
    Interrupted,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restart {
    NotRequested,
    Requested,
    WentDown,
}

pub struct Syncer<A: Agent, H: HaApi> {
    agent: A,
    ha: H,
    desired: BTreeMap<String, DesiredFile>,
    desired_digest: String,
    plan: Plan,
    metrics: Arc<Metrics>,
    mode: Mode,
    restart_guard_entity: Option<String>,
    restart_timeout: Duration,
    restart_down_timeout: Duration,
    restart_poll: Duration,
    reload_retry_delay: Duration,
    pending: Pending,
    agent_keeps_pending: bool,
    stop: Option<watch::Receiver<bool>>,
    prune_keep: u32,
    backoff: Backoff,
}

impl<A: Agent, H: HaApi> Syncer<A, H> {
    #[must_use]
    pub fn new(
        agent: A,
        ha: H,
        desired: BTreeMap<String, DesiredFile>,
        plan: Plan,
        metrics: Arc<Metrics>,
        mode: Mode,
        restart_guard_entity: Option<String>,
    ) -> Self {
        let desired_digest = crate::protocol::desired_digest(&desired);
        metrics.set_managed(desired.len());
        metrics.set_desired_digest(&desired_digest);
        Self {
            agent,
            ha,
            desired,
            desired_digest,
            plan,
            metrics,
            mode,
            restart_guard_entity,
            restart_timeout: RESTART_TIMEOUT,
            restart_down_timeout: RESTART_DOWN_TIMEOUT,
            restart_poll: RESTART_POLL,
            reload_retry_delay: RELOAD_RETRY_DELAY,
            pending: Pending::default(),
            agent_keeps_pending: false,
            stop: None,
            prune_keep: crate::config::DEFAULT_PRUNE_KEEP,
            backoff: Backoff::new(),
        }
    }

    #[must_use]
    pub fn with_restart_timeout(mut self, timeout: Duration) -> Self {
        self.restart_timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_restart_down_timeout(mut self, timeout: Duration) -> Self {
        self.restart_down_timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_restart_poll(mut self, poll: Duration) -> Self {
        self.restart_poll = poll;
        self
    }

    #[must_use]
    pub fn with_reload_retry_delay(mut self, delay: Duration) -> Self {
        self.reload_retry_delay = delay;
        self
    }

    #[must_use]
    pub fn with_prune_keep(mut self, keep: u32) -> Self {
        self.prune_keep = keep;
        self
    }

    #[must_use]
    pub fn with_stop(mut self, stop: watch::Receiver<bool>) -> Self {
        self.stop = Some(stop);
        self
    }

    fn set_pending(&mut self, pending: Pending) {
        self.metrics
            .set_restart_pending(self.plan.needs_restart(&pending.paths));
        self.pending = pending;
    }

    fn stop_requested(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| *stop.borrow())
    }

    async fn pause(&self, duration: Duration) -> Result<(), Stop> {
        let Some(stop) = &self.stop else {
            tokio::time::sleep(duration).await;
            return Ok(());
        };
        let mut stop = stop.clone();
        tokio::select! {
            () = tokio::time::sleep(duration) => Ok(()),
            Ok(_) = stop.wait_for(|requested| *requested) => Err(Stop::Interrupted),
        }
    }

    pub async fn cycle(&mut self) -> CycleReport {
        let started = Instant::now();
        match agent::version(&self.agent).await {
            Ok(version) => {
                self.metrics.set_agent_version(&version.to_string());
                if !(OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&version) {
                    tracing::error!(
                        expected = PROTOCOL_VERSION,
                        found = version,
                        "agent protocol version mismatch"
                    );
                    self.metrics.record_check(false, unix_now());
                    return CycleReport::new(Outcome::Failed, 0);
                }
                self.agent_keeps_pending = version >= PENDING_PROTOCOL_VERSION;
            }
            Err(error) => {
                tracing::error!(error = %error, "agent version call failed");
                self.metrics.record_check(false, unix_now());
                return CycleReport::new(Outcome::Failed, 0);
            }
        }

        let paths: Vec<String> = self.desired.keys().cloned().collect();
        let hashes = match agent::hashes(&self.agent, &paths).await {
            Ok(hashes) => hashes,
            Err(error) => {
                tracing::error!(error = %error, "agent hash call failed");
                self.metrics.record_check(false, unix_now());
                return CycleReport::new(Outcome::Failed, 0);
            }
        };
        let drifted = self.drifted(&hashes);
        self.metrics.set_drift(&drifted);
        let drift = drifted.len();

        if self.mode == Mode::Observe {
            tracing::info!(drift, "observed drift");
            self.metrics.record_check(true, unix_now());
            return CycleReport::new(Outcome::Observed, drift);
        }
        if self.agent_keeps_pending {
            match agent::pending(&self.agent).await {
                Ok(pending) => self.set_pending(pending),
                Err(error) => {
                    tracing::error!(error = %error, "agent pending call failed");
                    self.metrics.record_check(false, unix_now());
                    return CycleReport::new(Outcome::Failed, drift);
                }
            }
        }
        if drifted.is_empty() && self.pending.paths.is_empty() {
            tracing::debug!("no drift");
            self.backoff.reset();
            self.metrics.record_check(true, unix_now());
            return CycleReport::new(Outcome::Unchanged, 0);
        }
        if !self.backoff.allows(&self.desired_digest, started) {
            tracing::warn!(
                drift,
                failures = self.backoff.failures(),
                "desired set is in retry backoff"
            );
            self.metrics.record_check(false, unix_now());
            return CycleReport::new(Outcome::Backoff, drift);
        }
        if self.stop_requested() {
            return CycleReport::new(Outcome::Interrupted, drift);
        }

        let (backup, before) = if drifted.is_empty() {
            tracing::info!(
                files = self.pending.paths.len(),
                "delivered files are not activated yet"
            );
            (self.pending.backup.clone(), Pending::default())
        } else {
            let before = self.pending.clone();
            match self.deliver(&drifted).await {
                Ok(backup) => (Some(backup), before),
                Err(error) => {
                    tracing::error!(error = %error, drift, "agent apply failed");
                    if matches!(error, AgentError::Exit(Some(_))) {
                        self.set_pending(before);
                    }
                    self.metrics.record_apply_timestamp(unix_now());
                    self.metrics.count_apply(ApplyResult::Failed);
                    self.backoff.record_failure(&self.desired_digest, started);
                    self.metrics.record_check(false, unix_now());
                    return CycleReport::new(Outcome::Failed, drift);
                }
            }
        };

        let mut restart = Restart::NotRequested;
        match self.activate(&mut restart).await {
            Ok(()) => {
                if let Err(error) = self.clear_pending().await {
                    tracing::error!(error = %error, "activated files are still marked as pending");
                    self.backoff.record_failure(&self.desired_digest, started);
                    self.metrics.record_check(false, unix_now());
                    return CycleReport::new(Outcome::Failed, drift);
                }
                self.metrics.record_apply_timestamp(unix_now());
                self.metrics.count_apply(ApplyResult::Success);
                self.metrics.record_check(true, unix_now());
                self.backoff.reset();
                if let Err(error) = agent::prune(&self.agent, self.prune_keep).await {
                    tracing::warn!(error = %error, "prune failed");
                }
                tracing::info!(drift, "desired files applied and verified");
                CycleReport::new(
                    if drifted.is_empty() && restart != Restart::NotRequested {
                        Outcome::Restarted
                    } else {
                        Outcome::Applied
                    },
                    drift,
                )
            }
            Err(Stop::Deferred) => {
                if !drifted.is_empty() {
                    self.metrics.record_apply_timestamp(unix_now());
                    self.metrics.count_apply(ApplyResult::Deferred);
                }
                self.metrics.record_check(false, unix_now());
                tracing::warn!("restart deferred by guard entity");
                CycleReport::new(Outcome::Deferred, drift)
            }
            Err(Stop::Interrupted) => {
                tracing::warn!(?restart, "activation interrupted by shutdown");
                if restart == Restart::WentDown
                    && let Err(error) = self.clear_pending().await
                {
                    tracing::warn!(error = %error, "restarted files stay marked as pending");
                }
                CycleReport::new(Outcome::Interrupted, drift)
            }
            Err(Stop::Failed(reason)) => {
                tracing::error!(reason = %reason, "activation failed, rolling back");
                let rolled_back = self.rollback(backup.as_deref(), before, restart).await;
                self.metrics.record_apply_timestamp(unix_now());
                self.metrics.count_apply(if rolled_back {
                    ApplyResult::RolledBack
                } else {
                    ApplyResult::Failed
                });
                self.backoff.record_failure(&self.desired_digest, started);
                self.metrics.record_check(false, unix_now());
                CycleReport::new(
                    if rolled_back {
                        Outcome::RolledBack
                    } else {
                        Outcome::Failed
                    },
                    drift,
                )
            }
        }
    }

    async fn deliver(&mut self, drifted: &BTreeSet<String>) -> Result<String, AgentError> {
        let mut pending = self.pending.clone();
        pending.paths.extend(drifted.iter().cloned());
        self.set_pending(pending);
        let backup = agent::apply(&self.agent, &self.desired).await?;
        self.pending.backup.get_or_insert_with(|| backup.clone());
        tracing::info!(backup = %backup, drift = drifted.len(), "agent applied desired files");
        Ok(backup)
    }

    async fn clear_pending(&mut self) -> Result<(), AgentError> {
        if self.agent_keeps_pending {
            agent::activated(&self.agent).await?;
        }
        self.set_pending(Pending::default());
        Ok(())
    }

    fn drifted(&self, hashes: &BTreeMap<String, AgentHash>) -> BTreeSet<String> {
        self.desired
            .iter()
            .filter(|(path, file)| {
                hashes.get(path.as_str()) != Some(&AgentHash::Present(file.sha256.clone()))
            })
            .map(|(path, _)| path.clone())
            .collect()
    }

    async fn activate(&self, restart: &mut Restart) -> Result<(), Stop> {
        let paths = &self.pending.paths;
        let check = self
            .ha
            .check_config()
            .await
            .map_err(|error| Stop::Failed(format!("check_config request: {error}")))?;
        if !check.valid {
            let detail = check.errors.unwrap_or_default();
            return Err(Stop::Failed(format!(
                "check_config invalid: {}",
                truncate(&detail, 256)
            )));
        }
        let needs_restart = self.plan.needs_restart(paths);
        if needs_restart {
            self.restart_allowed().await?;
        }
        self.reload_and_verify(paths).await?;
        if needs_restart {
            self.restart_and_wait(restart).await?;
        }
        self.verify_hashes().await
    }

    async fn reload(&self, service: &str) -> Result<(), Stop> {
        let started = Instant::now();
        let result = self.ha.reload(service).await;
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match result {
            Ok(status) if (200..300).contains(&status) => {
                tracing::info!(service, status, elapsed_ms, "reload called");
                Ok(())
            }
            Ok(status) => {
                tracing::error!(service, status, elapsed_ms, "reload rejected");
                Err(Stop::Failed(format!("reload {service}: HTTP {status}")))
            }
            Err(error) => {
                tracing::error!(service, error = %error, elapsed_ms, "reload request failed");
                Err(Stop::Failed(format!("reload {service}: {error}")))
            }
        }
    }

    async fn reload_and_verify(&self, drifted: &BTreeSet<String>) -> Result<(), Stop> {
        for service in self.plan.reload_services(drifted) {
            self.reload(&service).await?;
        }
        let checks = self.plan.reload_checks(drifted);
        let mut attempt = 1;
        loop {
            let mut missing = Vec::new();
            let mut again: Vec<String> = Vec::new();
            for check in &checks {
                let absent = self.missing_after_reload(check).await?;
                if absent.is_empty() {
                    continue;
                }
                missing.extend(absent);
                for service in &check.reload {
                    if !again.contains(service) {
                        again.push(service.clone());
                    }
                }
            }
            if missing.is_empty() {
                if !checks.is_empty() {
                    tracing::info!(attempt, checks = checks.len(), "reload result verified");
                }
                return Ok(());
            }
            let missing = missing.join(",");
            tracing::warn!(
                attempt,
                missing = %truncate(&missing, 512),
                "reloaded configuration is not visible in Home Assistant"
            );
            if attempt >= RELOAD_ATTEMPTS {
                return Err(Stop::Failed(format!(
                    "reload had no effect after {attempt} attempts: {}",
                    truncate(&missing, 256)
                )));
            }
            self.pause(self.reload_retry_delay).await?;
            for service in &again {
                self.reload(service).await?;
            }
            attempt += 1;
        }
    }

    async fn missing_after_reload(&self, check: &ReloadCheck) -> Result<Vec<String>, Stop> {
        match check.kind {
            VerifyKind::Entities => {
                let mut missing = Vec::new();
                for name in &check.names {
                    let entity = check.qualified(name);
                    let exists = self
                        .ha
                        .entity_exists(&entity)
                        .await
                        .map_err(|error| Stop::Failed(format!("verify {entity}: {error}")))?;
                    if !exists {
                        missing.push(entity);
                    }
                }
                Ok(missing)
            }
            VerifyKind::Services => {
                let services = self
                    .ha
                    .domain_services(&check.domain)
                    .await
                    .map_err(|error| Stop::Failed(format!("verify {}: {error}", check.domain)))?;
                Ok(check
                    .names
                    .iter()
                    .filter(|name| !services.contains(name.as_str()))
                    .map(|name| check.qualified(name))
                    .collect())
            }
        }
    }

    async fn restart_allowed(&self) -> Result<(), Stop> {
        if let Some(entity) = self.restart_guard_entity.as_deref() {
            match self.ha.state(entity).await {
                Ok(state) if state == "off" => {}
                Ok(_) => return Err(Stop::Deferred),
                Err(error) => {
                    tracing::warn!(entity, error = %error, "guard state read failed; deferring");
                    return Err(Stop::Deferred);
                }
            }
        }
        Ok(())
    }

    async fn restart_and_wait(&self, restart: &mut Restart) -> Result<(), Stop> {
        if self.stop_requested() {
            return Err(Stop::Interrupted);
        }
        self.request_restart().await?;
        *restart = Restart::Requested;
        self.wait_for_ha_cycle(restart).await
    }

    async fn request_restart(&self) -> Result<(), Stop> {
        match self.ha.call_service("homeassistant.restart").await {
            Ok(()) => Ok(()),
            Err(error) if restart_in_progress(&error) => {
                tracing::warn!(error = %error, "restart request ended while HA was stopping");
                Ok(())
            }
            Err(error) => Err(Stop::Failed(format!("restart request: {error}"))),
        }
    }

    async fn wait_for_ha_cycle(&self, restart: &mut Restart) -> Result<(), Stop> {
        let down_deadline = Instant::now() + self.restart_down_timeout;
        loop {
            if self.ha.ping().await.is_err() {
                break;
            }
            if Instant::now() >= down_deadline {
                return Err(Stop::Failed(
                    "Home Assistant did not go down after the restart request".to_owned(),
                ));
            }
            self.pause(self.restart_poll).await?;
        }
        *restart = Restart::WentDown;
        let up_deadline = Instant::now() + self.restart_timeout;
        loop {
            if self.ha.ping().await.is_ok() {
                return Ok(());
            }
            if Instant::now() >= up_deadline {
                return Err(Stop::Failed(
                    "Home Assistant did not answer after restart".to_owned(),
                ));
            }
            self.pause(self.restart_poll).await?;
        }
    }

    async fn verify_hashes(&self) -> Result<(), Stop> {
        let paths: Vec<String> = self.desired.keys().cloned().collect();
        let hashes = agent::hashes(&self.agent, &paths)
            .await
            .map_err(|error| Stop::Failed(format!("verify hashes: {error}")))?;
        let remaining = self.drifted(&hashes);
        if !remaining.is_empty() {
            return Err(Stop::Failed(format!(
                "hash mismatch after apply: {}",
                remaining.into_iter().collect::<Vec<_>>().join(",")
            )));
        }
        Ok(())
    }

    async fn rollback(&mut self, backup: Option<&str>, before: Pending, restart: Restart) -> bool {
        let Some(backup) = backup else {
            tracing::error!("no backup is known for the delivered files");
            return false;
        };
        let restored = match agent::restore(&self.agent, backup).await {
            Ok(()) => true,
            Err(error) => {
                tracing::error!(error = %error, backup, "agent restore failed");
                false
            }
        };
        for service in self.plan.reload_services(&self.pending.paths) {
            if self.reload(&service).await.is_err() {
                tracing::error!(service, "rollback reload failed");
            }
        }
        if restart != Restart::NotRequested
            && let Err(error) = self.ha.call_service("homeassistant.restart").await
        {
            tracing::error!(error = %error, "rollback restart failed");
        }
        if restored {
            self.set_pending(before);
            tracing::warn!(backup, "rolled back to the previous files");
        }
        restored
    }
}

fn restart_in_progress(error: &HaError) -> bool {
    match error {
        HaError::Transport(_)
        | HaError::Client(home_ha::Error::Transport { .. })
        | HaError::Client(home_ha::Error::WebSocket { .. }) => true,
        HaError::Status(status) | HaError::Client(home_ha::Error::Status { status, .. }) => {
            *status >= 500
        }
        HaError::Client(_) | HaError::Decode => false,
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

fn truncate(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

#[must_use]
pub fn describe_agent_error(error: &AgentError) -> &'static str {
    match error {
        AgentError::Transport(_) => "transport",
        AgentError::Exit(_) => "exit",
        AgentError::Protocol(_) => "protocol",
        AgentError::EmptyBackup => "backup",
    }
}

#[must_use]
pub fn describe_ha_error(error: &HaError) -> &'static str {
    match error {
        HaError::Client(_) => "client",
        HaError::Transport(_) => "transport",
        HaError::Status(_) => "status",
        HaError::Decode => "decode",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::{Path, State};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use base64::Engine as _;
    use home_secret::Token;
    use serde_json::json;
    use sha2::{Digest as _, Sha256};

    use super::*;
    use crate::agent::{AgentAnswer, AgentFuture};
    use crate::ha::Ha;
    use crate::manifest::Plan;
    use crate::protocol::{self, DesiredFile};

    fn sha(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn desired(pairs: &[(&str, &[u8])]) -> BTreeMap<String, DesiredFile> {
        pairs
            .iter()
            .map(|(path, content)| {
                (
                    (*path).to_owned(),
                    DesiredFile {
                        sha256: sha(content),
                        content: content.to_vec(),
                    },
                )
            })
            .collect()
    }

    fn manifest_for(desired: &BTreeMap<String, DesiredFile>) -> String {
        let mut manifest = String::from("files:\n");
        for path in desired.keys() {
            let _ = writeln!(manifest, "  - glob: \"{path}\"");
            if path.ends_with("shell_commands.yaml") {
                manifest.push_str("    restart: true\n");
            } else if path.contains("custom_sentences") {
                manifest.push_str("    reload: [\"conversation.reload\"]\n");
            } else {
                manifest.push_str("    reload: [\"script.reload\"]\n");
            }
        }
        manifest
    }

    struct FakeAgent {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
        corrupt_after_apply: bool,
        lose_apply_answer: bool,
        fail_restore: bool,
        pending: Mutex<Pending>,
        saved_pending: Mutex<Pending>,
        version: String,
        calls: Mutex<Vec<String>>,
        restore_calls: AtomicUsize,
        snapshots: Mutex<BTreeMap<String, Option<Vec<u8>>>>,
    }

    impl FakeAgent {
        fn new(files: &[(&str, &[u8])]) -> Self {
            Self {
                files: Mutex::new(
                    files
                        .iter()
                        .map(|(path, content)| ((*path).to_owned(), content.to_vec()))
                        .collect(),
                ),
                corrupt_after_apply: false,
                lose_apply_answer: false,
                fail_restore: false,
                pending: Mutex::new(Pending::default()),
                saved_pending: Mutex::new(Pending::default()),
                version: format!("ha-config-agent {PROTOCOL_VERSION}\n"),
                calls: Mutex::new(Vec::new()),
                restore_calls: AtomicUsize::new(0),
                snapshots: Mutex::new(BTreeMap::new()),
            }
        }

        fn hash_of(&self, path: &str) -> Option<String> {
            let files = self.files.lock().expect("files");
            files.get(path).map(|content| {
                if self.corrupt_after_apply {
                    sha(&[content.as_slice(), b"corrupt"].concat())
                } else {
                    sha(content)
                }
            })
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls").clone()
        }
    }

    impl Agent for FakeAgent {
        fn call<'a>(&'a self, verb: &'a str, stdin: &'a [u8]) -> AgentFuture<'a, AgentAnswer> {
            Box::pin(async move {
                self.calls.lock().expect("calls").push(verb.to_owned());
                let stdout = match verb {
                    "version" => self.version.clone().into_bytes(),
                    "hashes" => {
                        let text = std::str::from_utf8(stdin).expect("stdin");
                        let mut out = String::new();
                        for path in text.lines().filter(|line| !line.is_empty()) {
                            match self.hash_of(path) {
                                Some(hash) => {
                                    let _ = writeln!(out, "{hash} {path}");
                                }
                                None => {
                                    let _ = writeln!(out, "MISSING {path}");
                                }
                            }
                        }
                        out.into_bytes()
                    }
                    "apply" => {
                        let text = std::str::from_utf8(stdin).expect("stdin");
                        let mut changed = BTreeSet::new();
                        {
                            let mut snapshots = self.snapshots.lock().expect("snapshots");
                            snapshots.clear();
                            let mut files = self.files.lock().expect("files");
                            for line in text.lines().filter(|line| !line.is_empty()) {
                                let (path, rest) = line.split_once(' ').expect("path");
                                let (hash, encoded) = rest.split_once(' ').expect("hash");
                                let content = base64::engine::general_purpose::STANDARD
                                    .decode(encoded)
                                    .expect("base64");
                                assert_eq!(sha(&content), hash);
                                if files.get(path) != Some(&content) {
                                    changed.insert(path.to_owned());
                                }
                                snapshots.insert(path.to_owned(), files.get(path).cloned());
                                files.insert(path.to_owned(), content);
                            }
                            drop(files);
                            drop(snapshots);
                        }
                        {
                            let mut pending = self.pending.lock().expect("pending");
                            *self.saved_pending.lock().expect("saved") = pending.clone();
                            pending
                                .backup
                                .get_or_insert_with(|| "20260101T000000Z".to_owned());
                            pending.paths.extend(changed);
                        }
                        if self.lose_apply_answer {
                            return Ok(AgentAnswer {
                                stdout: Vec::new(),
                                exit_code: None,
                            });
                        }
                        b"20260101T000000Z\n".to_vec()
                    }
                    verb if verb.starts_with("restore ") => {
                        self.restore_calls.fetch_add(1, Ordering::Relaxed);
                        if self.fail_restore {
                            return Ok(AgentAnswer {
                                stdout: Vec::new(),
                                exit_code: Some(1),
                            });
                        }
                        *self.pending.lock().expect("pending") =
                            self.saved_pending.lock().expect("saved").clone();
                        {
                            let snapshots = self.snapshots.lock().expect("snapshots");
                            let mut files = self.files.lock().expect("files");
                            for (path, previous) in snapshots.iter() {
                                match previous {
                                    Some(content) => {
                                        files.insert(path.clone(), content.clone());
                                    }
                                    None => {
                                        files.remove(path);
                                    }
                                }
                            }
                            drop(files);
                            drop(snapshots);
                        }
                        Vec::new()
                    }
                    "pending" => {
                        let pending = self.pending.lock().expect("pending").clone();
                        let mut out = String::new();
                        for line in pending.backup.iter().chain(&pending.paths) {
                            let _ = writeln!(out, "{line}");
                        }
                        out.into_bytes()
                    }
                    "activated" => {
                        *self.pending.lock().expect("pending") = Pending::default();
                        Vec::new()
                    }
                    verb if verb.starts_with("prune ") => Vec::new(),
                    other => panic!("unexpected verb {other}"),
                };
                Ok(AgentAnswer {
                    stdout,
                    exit_code: Some(0),
                })
            })
        }
    }

    #[derive(Clone)]
    struct FakeHaState {
        config_valid: bool,
        reload_status: u16,
        restart_status: u16,
        restart_down_pings: usize,
        down_pings: Arc<Mutex<usize>>,
        guard_state: Arc<Mutex<String>>,
        calls: Arc<Mutex<Vec<String>>>,
        ignored_reloads: Arc<Mutex<usize>>,
        reload_effects: BTreeMap<String, Vec<String>>,
        loaded: Arc<Mutex<BTreeSet<String>>>,
    }

    impl FakeHaState {
        fn new() -> Self {
            Self {
                config_valid: true,
                reload_status: 200,
                restart_status: 200,
                restart_down_pings: 1,
                down_pings: Arc::new(Mutex::new(0)),
                guard_state: Arc::new(Mutex::new("off".to_owned())),
                calls: Arc::new(Mutex::new(Vec::new())),
                ignored_reloads: Arc::new(Mutex::new(0)),
                reload_effects: BTreeMap::new(),
                loaded: Arc::new(Mutex::new(BTreeSet::new())),
            }
        }

        fn with_effect(mut self, service: &str, names: &[&str]) -> Self {
            self.reload_effects.insert(
                service.to_owned(),
                names.iter().map(|name| (*name).to_owned()).collect(),
            );
            self
        }

        fn ignore_reloads(&self, count: usize) {
            *self.ignored_reloads.lock().expect("ignored") = count;
        }

        fn reload(&self, service: &str) {
            let mut ignored = self.ignored_reloads.lock().expect("ignored");
            if *ignored > 0 {
                *ignored -= 1;
                return;
            }
            drop(ignored);
            if let Some(names) = self.reload_effects.get(service) {
                self.loaded
                    .lock()
                    .expect("loaded")
                    .extend(names.iter().cloned());
            }
        }

        fn set_guard(&self, state: &str) {
            *self.guard_state.lock().expect("guard") = state.to_owned();
        }
    }

    async fn start_ha(state: FakeHaState) -> String {
        let app = Router::new()
            .route(
                "/api/config/core/check_config",
                post(|State(state): State<FakeHaState>| async move {
                    state
                        .calls
                        .lock()
                        .expect("calls")
                        .push("check_config".to_owned());
                    let body = if state.config_valid {
                        json!({"result": "valid", "errors": null})
                    } else {
                        json!({"result": "invalid", "errors": {"scripts.yaml": "bad yaml"}})
                    };
                    Json(body)
                }),
            )
            .route(
                "/api/services/{domain}/{service}",
                post(
                    |State(state): State<FakeHaState>,
                     Path((domain, service)): Path<(String, String)>| async move {
                        let name = format!("{domain}.{service}");
                        state.calls.lock().expect("calls").push(name);
                        if service == "restart" {
                            *state.down_pings.lock().expect("down pings") =
                                state.restart_down_pings;
                            if state.restart_status != 200 {
                                let status = axum::http::StatusCode::from_u16(state.restart_status)
                                    .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
                                return (status, Json(json!({})));
                            }
                            return (axum::http::StatusCode::OK, Json(json!({})));
                        }
                        let status = if state.reload_status == 200 {
                            state.reload(&format!("{domain}.{service}"));
                            axum::http::StatusCode::OK
                        } else {
                            axum::http::StatusCode::INTERNAL_SERVER_ERROR
                        };
                        (status, Json(json!({})))
                    },
                ),
            )
            .route(
                "/api/states/{entity}",
                get(
                    |State(state): State<FakeHaState>, Path(entity): Path<String>| async move {
                        if entity.starts_with("script.")
                            && !state.loaded.lock().expect("loaded").contains(&entity)
                        {
                            return (
                                axum::http::StatusCode::NOT_FOUND,
                                Json(json!({"message": "Entity not found."})),
                            );
                        }
                        let guard = state.guard_state.lock().expect("guard").clone();
                        (
                            axum::http::StatusCode::OK,
                            Json(json!({"entity_id": entity, "state": guard})),
                        )
                    },
                ),
            )
            .route(
                "/api/services",
                get(|State(state): State<FakeHaState>| async move {
                    let services: serde_json::Map<String, serde_json::Value> = state
                        .loaded
                        .lock()
                        .expect("loaded")
                        .iter()
                        .filter_map(|name| name.strip_prefix("rest_command."))
                        .map(|name| (name.to_owned(), json!({})))
                        .collect();
                    Json(json!([
                        {"domain": "script", "services": {"reload": {}}},
                        {"domain": "rest_command", "services": services},
                    ]))
                }),
            )
            .route(
                "/api/",
                get(|State(state): State<FakeHaState>| async move {
                    let down = {
                        let mut remaining = state.down_pings.lock().expect("down pings");
                        if *remaining > 0 {
                            *remaining -= 1;
                            true
                        } else {
                            false
                        }
                    };
                    if down {
                        return (
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({"message": "restarting"})),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({"message": "API running."})),
                    )
                }),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!("http://{address}")
    }

    fn syncer(
        agent: FakeAgent,
        desired: BTreeMap<String, DesiredFile>,
        ha_url: &str,
        metrics: Arc<Metrics>,
        guard: Option<&str>,
    ) -> Syncer<FakeAgent, Ha> {
        let plan = Plan::parse(&manifest_for(&desired), &desired).expect("plan");
        Syncer::new(
            agent,
            Ha::new(ha_url, Token::new("test-token")).expect("ha"),
            desired,
            plan,
            metrics,
            Mode::Apply,
            guard.map(str::to_owned),
        )
        .with_restart_timeout(Duration::from_secs(2))
        .with_restart_down_timeout(Duration::from_secs(2))
        .with_restart_poll(Duration::from_millis(10))
    }

    const VERIFIED_MANIFEST: &str = r#"
files:
  - glob: "scripts.yaml"
    reload: ["script.reload"]
    verify: { entities: "script" }
  - glob: "rest_commands.yaml"
    reload: ["rest_command.reload"]
    verify: { services: "rest_command" }
"#;

    const SCRIPTS: &[u8] = b"music_queue_build:\n  sequence: []\n";
    const REST_COMMANDS: &[u8] = b"spotify_token:\n  url: http://192.0.2.1\n";

    fn verified_syncer(ha_url: &str) -> Syncer<FakeAgent, Ha> {
        let agent = FakeAgent::new(&[
            ("scripts.yaml", b"old: 1\n"),
            ("rest_commands.yaml", b"old: 1\n"),
        ]);
        let desired = desired(&[
            ("scripts.yaml", SCRIPTS),
            ("rest_commands.yaml", REST_COMMANDS),
        ]);
        let plan = Plan::parse(VERIFIED_MANIFEST, &desired).expect("plan");
        Syncer::new(
            agent,
            Ha::new(ha_url, Token::new("test-token")).expect("ha"),
            desired,
            plan,
            Arc::new(Metrics::new(Mode::Apply)),
            Mode::Apply,
            None,
        )
        .with_reload_retry_delay(Duration::from_millis(10))
    }

    fn verified_ha() -> FakeHaState {
        FakeHaState::new()
            .with_effect("script.reload", &["script.music_queue_build"])
            .with_effect("rest_command.reload", &["rest_command.spotify_token"])
    }

    #[tokio::test]
    async fn both_reloads_run_and_their_result_is_verified() {
        let ha = verified_ha();
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut syncer = verified_syncer(&url);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert_eq!(report.drift, 2);
        assert_eq!(
            calls.lock().expect("calls").clone(),
            ["check_config", "script.reload", "rest_command.reload"]
        );
    }

    #[tokio::test]
    async fn a_reload_without_effect_is_repeated() {
        let ha = verified_ha();
        ha.ignore_reloads(2);
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut syncer = verified_syncer(&url);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert_eq!(
            calls.lock().expect("calls").clone(),
            [
                "check_config",
                "script.reload",
                "rest_command.reload",
                "script.reload",
                "rest_command.reload",
            ]
        );
    }

    #[tokio::test]
    async fn a_reload_that_never_takes_effect_is_rolled_back() {
        let ha = verified_ha();
        ha.ignore_reloads(usize::MAX);
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut syncer = verified_syncer(&url);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        let script_reloads = calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| *call == "script.reload")
            .count();
        assert_eq!(script_reloads, RELOAD_ATTEMPTS as usize + 1);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn no_drift_only_reports_metrics() {
        let ha = FakeHaState::new();
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("scripts.yaml", b"a: 1\n")]);
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Unchanged);
        assert_eq!(report.drift, 0);
        assert!(calls.lock().expect("calls").is_empty());
        assert!(!syncer.agent.calls().iter().any(|call| call == "apply"));
        let text = metrics.render();
        assert!(text.contains("ha_config_sync_last_check_success 1\n"));
        assert!(text.contains("ha_config_sync_drift_files 0\n"));
    }

    #[tokio::test]
    async fn apply_success_reloads_and_verifies() {
        let ha = FakeHaState::new();
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert_eq!(report.drift, 1);
        assert_eq!(
            calls.lock().expect("calls").as_slice(),
            ["check_config", "script.reload"]
        );
        assert!(
            syncer
                .agent
                .calls()
                .iter()
                .any(|call| call.starts_with("prune "))
        );
        let text = metrics.render();
        assert!(text.contains("ha_config_sync_apply_total{result=\"success\"} 1\n"));
        assert!(text.contains("ha_config_sync_last_check_success 1\n"));
    }

    #[tokio::test]
    async fn invalid_config_is_rolled_back_and_reloaded() {
        let mut ha = FakeHaState::new();
        ha.config_valid = false;
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            calls.lock().expect("calls").as_slice(),
            ["check_config", "script.reload"]
        );
        assert_eq!(
            syncer.agent.files.lock().expect("files")["scripts.yaml"],
            b"a: 0\n"
        );
        let text = metrics.render();
        assert!(text.contains("ha_config_sync_apply_total{result=\"rolled_back\"} 1\n"));
    }

    #[tokio::test]
    async fn a_reload_error_is_rolled_back() {
        let mut ha = FakeHaState::new();
        ha.reload_status = 500;
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            metrics
                .render()
                .matches("ha_config_sync_apply_total{result=\"rolled_back\"} 1")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn a_restart_is_deferred_while_the_guard_is_on() {
        let ha = FakeHaState::new();
        ha.set_guard("on");
        let calls = ha.calls.clone();
        let url = start_ha(ha.clone()).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(
            agent,
            desired,
            &url,
            metrics.clone(),
            Some("input_boolean.alarm_ringing"),
        );
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Deferred);
        let calls = calls.lock().expect("calls").clone();
        assert_eq!(calls, ["check_config"]);
        assert!(!calls.iter().any(|call| call == "homeassistant.restart"));
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 0);
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_apply_total{result=\"deferred\"} 1\n")
        );
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_restart_pending 1\n")
        );

        ha.set_guard("off");
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Restarted);
        assert_eq!(report.drift, 0);
        assert!(
            ha.calls
                .lock()
                .expect("calls")
                .iter()
                .any(|call| call == "homeassistant.restart")
        );
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_restart_pending 0\n")
        );
    }

    #[tokio::test]
    async fn a_hash_mismatch_after_apply_is_rolled_back() {
        let ha = FakeHaState::new();
        let url = start_ha(ha).await;
        let mut agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        agent.corrupt_after_apply = true;
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn a_pending_restart_survives_drift_in_other_files() {
        let ha = FakeHaState::new();
        ha.set_guard("on");
        let url = start_ha(ha.clone()).await;
        let agent = FakeAgent::new(&[
            ("scripts.yaml", b"old\n"),
            ("shell_commands.yaml", b"old\n"),
        ]);
        let desired = desired(&[
            ("scripts.yaml", b"new\n"),
            ("shell_commands.yaml", b"new\n"),
        ]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(
            agent,
            desired,
            &url,
            metrics.clone(),
            Some("input_boolean.alarm_ringing"),
        );
        assert_eq!(syncer.cycle().await.outcome, Outcome::Deferred);
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_restart_pending 1\n")
        );

        ha.set_guard("off");
        syncer
            .agent
            .files
            .lock()
            .expect("files")
            .insert("scripts.yaml".to_owned(), b"tampered\n".to_vec());
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert!(
            ha.calls
                .lock()
                .expect("calls")
                .iter()
                .any(|call| call == "homeassistant.restart")
        );
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_restart_pending 0\n")
        );
    }

    async fn lost_apply_answer(version: u32) {
        let ha = FakeHaState::new();
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        agent.version = format!("ha-config-agent {version}\n");
        agent.lose_apply_answer = true;
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        assert_eq!(syncer.cycle().await.outcome, Outcome::Failed);
        assert!(calls.lock().expect("calls").is_empty());

        assert_eq!(syncer.cycle().await.outcome, Outcome::Backoff);
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_last_check_success 0\n")
        );

        syncer.backoff.reset();
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert_eq!(report.drift, 0);
        assert_eq!(
            calls.lock().expect("calls").as_slice(),
            ["check_config", "script.reload"]
        );
        assert_eq!(syncer.cycle().await.outcome, Outcome::Unchanged);
    }

    #[tokio::test]
    async fn files_delivered_with_a_lost_answer_are_activated_later() {
        lost_apply_answer(PROTOCOL_VERSION).await;
        lost_apply_answer(OLDEST_PROTOCOL_VERSION).await;
    }

    #[tokio::test]
    async fn a_new_process_finishes_the_deferred_restart_of_the_old_one() {
        let ha = FakeHaState::new();
        ha.set_guard("on");
        let url = start_ha(ha.clone()).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let guard = Some("input_boolean.alarm_ringing");
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut old = syncer(agent, desired.clone(), &url, metrics, guard);
        assert_eq!(old.cycle().await.outcome, Outcome::Deferred);

        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut new = syncer(old.agent, desired, &url, metrics.clone(), guard);
        assert_eq!(new.cycle().await.outcome, Outcome::Deferred);
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_restart_pending 1\n")
        );
        ha.set_guard("off");
        assert_eq!(new.cycle().await.outcome, Outcome::Restarted);
        assert_eq!(new.cycle().await.outcome, Outcome::Unchanged);
    }

    #[tokio::test]
    async fn a_failed_restore_never_becomes_a_successful_check() {
        let mut ha = FakeHaState::new();
        ha.config_valid = false;
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        agent.fail_restore = true;
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        assert_eq!(syncer.cycle().await.outcome, Outcome::Failed);

        syncer.backoff.reset();
        syncer.agent.fail_restore = false;
        calls.lock().expect("calls").clear();
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(report.drift, 0);
        assert_eq!(
            calls.lock().expect("calls").first().map(String::as_str),
            Some("check_config")
        );
        assert_eq!(
            syncer.agent.files.lock().expect("files")["scripts.yaml"],
            b"a: 0\n"
        );
    }

    #[tokio::test]
    async fn a_failed_deferred_restart_waits_for_the_backoff() {
        let mut ha = FakeHaState::new();
        ha.restart_down_pings = 0;
        ha.set_guard("on");
        let calls = ha.calls.clone();
        let url = start_ha(ha.clone()).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(
            agent,
            desired,
            &url,
            metrics,
            Some("input_boolean.alarm_ringing"),
        )
        .with_restart_down_timeout(Duration::from_millis(50));
        assert_eq!(syncer.cycle().await.outcome, Outcome::Deferred);
        ha.set_guard("off");
        assert_eq!(syncer.cycle().await.outcome, Outcome::RolledBack);
        calls.lock().expect("calls").clear();
        assert_eq!(syncer.cycle().await.outcome, Outcome::Backoff);
        assert!(calls.lock().expect("calls").is_empty());
    }

    async fn stopped_during_restart(down_pings: usize) -> Syncer<FakeAgent, Ha> {
        let mut ha = FakeHaState::new();
        ha.restart_down_pings = down_pings;
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let (request_stop, stop) = watch::channel(false);
        let mut syncer = syncer(agent, desired, &url, metrics, None)
            .with_restart_timeout(Duration::from_secs(60))
            .with_restart_down_timeout(Duration::from_secs(60))
            .with_stop(stop);
        let report = tokio::time::timeout(Duration::from_secs(10), async {
            let (report, ()) = tokio::join!(syncer.cycle(), async {
                while !calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .any(|call| call == "homeassistant.restart")
                {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                request_stop.send(true).expect("stop");
            });
            report
        })
        .await
        .expect("cycle ends soon after the stop request");
        assert_eq!(report.outcome, Outcome::Interrupted);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 0);
        syncer
    }

    #[tokio::test]
    async fn a_stop_request_ends_the_restart_wait_without_a_rollback() {
        let before_down = stopped_during_restart(0).await;
        assert!(
            !before_down
                .agent
                .pending
                .lock()
                .expect("pending")
                .paths
                .is_empty()
        );
        let after_down = stopped_during_restart(usize::MAX).await;
        assert!(
            after_down
                .agent
                .pending
                .lock()
                .expect("pending")
                .paths
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_restart_5xx_is_treated_as_in_progress() {
        let mut ha = FakeHaState::new();
        ha.restart_status = 500;
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Applied);
        assert!(
            calls
                .lock()
                .expect("calls")
                .iter()
                .any(|call| call == "homeassistant.restart")
        );
        assert_eq!(
            metrics
                .render()
                .matches("ha_config_sync_apply_total{result=\"success\"} 1")
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn a_restart_4xx_is_a_failure_and_rolls_back() {
        let mut ha = FakeHaState::new();
        ha.restart_status = 403;
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_apply_total{result=\"rolled_back\"} 1\n")
        );
    }

    #[tokio::test]
    async fn a_restart_that_never_goes_down_is_a_failure() {
        let mut ha = FakeHaState::new();
        ha.restart_down_pings = 0;
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("shell_commands.yaml", b"a: 0\n")]);
        let desired = desired(&[("shell_commands.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics.clone(), None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::RolledBack);
        assert_eq!(syncer.agent.restore_calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn restart_error_classification() {
        assert!(restart_in_progress(&HaError::Status(503)));
        assert!(restart_in_progress(&HaError::Status(500)));
        assert!(!restart_in_progress(&HaError::Status(400)));
        assert!(!restart_in_progress(&HaError::Decode));
        assert!(restart_in_progress(&HaError::Client(
            home_ha::Error::Status {
                op: "call service",
                status: 502,
                message: "bad gateway".to_owned(),
            }
        )));
        assert!(!restart_in_progress(&HaError::Client(
            home_ha::Error::Status {
                op: "call service",
                status: 401,
                message: "unauthorized".to_owned(),
            }
        )));
    }

    #[tokio::test]
    async fn observe_mode_never_applies() {
        let ha = FakeHaState::new();
        let url = start_ha(ha).await;
        let agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Observe));
        let plan = Plan::parse(&manifest_for(&desired), &desired).expect("plan");
        let mut syncer = Syncer::new(
            agent,
            Ha::new(&url, Token::new("t")).expect("ha"),
            desired,
            plan,
            metrics.clone(),
            Mode::Observe,
            None,
        );
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Observed);
        assert_eq!(report.drift, 1);
        assert!(!syncer.agent.calls().iter().any(|call| call == "apply"));
        assert!(
            metrics
                .render()
                .contains("ha_config_sync_drift{file=\"scripts.yaml\"} 1\n")
        );
    }

    #[tokio::test]
    async fn version_mismatch_stops_the_cycle() {
        let ha = FakeHaState::new();
        let calls = ha.calls.clone();
        let url = start_ha(ha).await;
        let mut agent = FakeAgent::new(&[("scripts.yaml", b"a: 0\n")]);
        agent.version = "ha-config-agent 99\n".to_owned();
        let desired = desired(&[("scripts.yaml", b"a: 1\n")]);
        let metrics = Arc::new(Metrics::new(Mode::Apply));
        let mut syncer = syncer(agent, desired, &url, metrics, None);
        let report = syncer.cycle().await;
        assert_eq!(report.outcome, Outcome::Failed);
        assert!(calls.lock().expect("calls").is_empty());
        assert!(!syncer.agent.calls().iter().any(|call| call == "hashes"));
    }

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(Backoff::delay(1), Duration::from_secs(300));
        assert_eq!(Backoff::delay(2), Duration::from_secs(600));
        assert_eq!(Backoff::delay(3), Duration::from_secs(1200));
        assert_eq!(Backoff::delay(20), BACKOFF_CAP);
    }

    #[test]
    fn backoff_is_scoped_to_one_digest() {
        let now = Instant::now();
        let mut backoff = Backoff::new();
        backoff.record_failure("digest-a", now);
        assert!(!backoff.allows("digest-a", now));
        assert!(backoff.allows("digest-b", now));
        assert!(backoff.allows("digest-a", now + BACKOFF_BASE));
        backoff.record_failure("digest-a", now + BACKOFF_BASE);
        assert_eq!(backoff.failures(), 2);
        assert!(!backoff.allows("digest-a", now + BACKOFF_BASE + Duration::from_secs(300)));
        backoff.reset();
        assert!(backoff.allows("digest-a", now));
    }

    #[test]
    fn backup_ids_are_validated() {
        assert!(protocol::is_backup_id("20260101T000000Z"));
        assert!(protocol::is_backup_id("20260101T000000Z-2"));
        assert!(!protocol::is_backup_id("../../etc"));
        assert!(!protocol::is_backup_id("20260101T000000Z/../x"));
        assert!(!protocol::is_backup_id(""));
        assert!(!protocol::is_backup_id("20260101T000000Z-"));
    }

    #[test]
    fn error_descriptions_are_stable() {
        assert_eq!(describe_agent_error(&AgentError::Exit(Some(1))), "exit");
        assert_eq!(describe_ha_error(&HaError::Decode), "decode");
    }
}
