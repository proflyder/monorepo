use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::base::{Base, BuiltinTokens};
use crate::config::{InstanceConfig, SecretEnv, is_env_name};
use crate::overlay::{self, OverlayState};
use crate::runner::BoxFuture;
use crate::workspace::Workspace;

const MAX_SECRET_BYTES: u64 = 64 * 1024;
const IDLE_POLL: Duration = Duration::from_secs(5);
const RESTART_WAIT_LIMIT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug)]
pub struct RestartPolicy {
    pub poll: Duration,
    pub wait_limit: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            poll: IDLE_POLL,
            wait_limit: RESTART_WAIT_LIMIT,
        }
    }
}

pub type Notifier = Arc<dyn Fn(String) -> BoxFuture<'static, ()> + Send + Sync>;

pub struct SecretFiles {
    pub env: SecretEnv,
    pub skipped: Vec<String>,
}

pub fn read_secret_dir(dir: &Path) -> std::io::Result<SecretFiles> {
    let mut files = SecretFiles {
        env: SecretEnv::default(),
        skipped: Vec::new(),
    };
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::metadata(&path)?;
        if !meta.is_file() {
            continue;
        }
        if !is_env_name(&name) || meta.len() > MAX_SECRET_BYTES {
            files.skipped.push(name);
            continue;
        }
        let value = std::fs::read_to_string(&path)?;
        files
            .env
            .0
            .insert(name, value.trim_end_matches(['\r', '\n']).to_owned());
    }
    Ok(files)
}

pub fn add_secret_env(config: &mut InstanceConfig, files: SecretFiles) -> Vec<String> {
    let mut skipped = files.skipped;
    let Some((process, guarantees)) = config.process_and_guarantees_mut() else {
        return skipped;
    };
    for (name, value) in files.env.0 {
        if crate::isolation::reserved_env(process, guarantees, &name) {
            skipped.push(name);
        } else {
            process.secret_env.0.insert(name, value);
        }
    }
    skipped
}

#[derive(Default)]
struct Pending {
    seen: u64,
    error: Option<String>,
    notified: Option<String>,
}

pub struct Runtime {
    base: InstanceConfig,
    tokens: BuiltinTokens,
    workspace: Option<Arc<Workspace>>,
    overlay_path: PathBuf,
    state: OverlayState,
    applied: u64,
    pending: Mutex<Pending>,
    restart_pending: AtomicBool,
    restart: CancellationToken,
    skipped_secrets: Vec<String>,
    notifier: Mutex<Option<Notifier>>,
}

impl Runtime {
    pub async fn start(
        prepared: Base,
        workspace: Option<Workspace>,
    ) -> (Arc<Self>, InstanceConfig) {
        let Base {
            config: base,
            tokens,
            skipped_secrets,
        } = prepared;
        let workspace = workspace.map(Arc::new);
        let overlay_path = base
            .workspace
            .as_ref()
            .map(|config| config.overlay.clone())
            .unwrap_or_default();
        let sync_error = match &workspace {
            Some(workspace) => workspace.sync().await.err(),
            None => None,
        };
        if let Some(error) = &sync_error {
            eprintln!("agent-host: workspace sync failed: {error}");
        }
        let root = workspace
            .as_ref()
            .filter(|workspace| workspace.has_checkout())
            .map(|workspace| workspace.dir().to_path_buf());
        let mut outcome = overlay::apply(&base, root.as_deref(), &overlay_path);
        if workspace.is_some() && root.is_none() {
            outcome.state = OverlayState::Invalid(format!(
                "workspace is not available: {}",
                sync_error.unwrap_or_else(|| "no checkout".into())
            ));
        }
        if let OverlayState::Invalid(error) = &outcome.state {
            eprintln!("agent-host: workspace overlay ignored: {error}");
        }
        let runtime = Arc::new(Self {
            base,
            tokens,
            workspace,
            overlay_path,
            applied: outcome.fingerprint,
            pending: Mutex::new(Pending {
                seen: outcome.fingerprint,
                ..Pending::default()
            }),
            state: outcome.state,
            restart_pending: AtomicBool::new(false),
            restart: CancellationToken::new(),
            skipped_secrets,
            notifier: Mutex::new(None),
        });
        (runtime, outcome.config)
    }

    pub fn candidate(&self, config: InstanceConfig) -> Result<InstanceConfig, String> {
        let base = Base::load(config, self.tokens.clone())?.config;
        let root = self
            .workspace
            .as_ref()
            .filter(|workspace| workspace.has_checkout())
            .map(|workspace| workspace.dir().to_path_buf());
        if root.is_none() {
            return Ok(base);
        }
        let outcome = overlay::apply(&base, root.as_deref(), &self.overlay_path);
        match outcome.state {
            OverlayState::Invalid(error) => Err(error),
            _ => Ok(outcome.config),
        }
    }

    #[must_use]
    pub fn workspace(&self) -> Option<&Arc<Workspace>> {
        self.workspace.as_ref()
    }

    #[must_use]
    pub fn restart_token(&self) -> CancellationToken {
        self.restart.clone()
    }

    #[must_use]
    pub const fn overlay_state(&self) -> &OverlayState {
        &self.state
    }

    pub async fn set_notifier(&self, notifier: Notifier) {
        *self.notifier.lock().unwrap_or_else(PoisonError::into_inner) = Some(notifier);
        if let OverlayState::Invalid(error) = &self.state {
            self.notify_once(error.clone()).await;
        }
    }

    async fn notify_once(&self, error: String) {
        let notifier = {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            if pending.notified.as_ref() == Some(&error) {
                return;
            }
            pending.notified = Some(error.clone());
            drop(pending);
            self.notifier
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        };
        if let Some(notifier) = notifier {
            notifier(format!(
                "agent-host {}: the workspace overlay is invalid, running on the base configuration.\n{error}",
                self.base.instance
            ))
            .await;
        }
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let pending_error = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .error
            .clone();
        let mut overlay = self.state.status();
        overlay["restart_pending"] = json!(self.restart_pending.load(Ordering::SeqCst));
        if let Some(error) = &pending_error {
            overlay["pending_error"] = json!(error);
        }
        json!({
            "workspace": self.workspace.as_ref().map(|workspace| workspace.status()),
            "overlay": overlay,
            "skipped_secrets": self.skipped_secrets,
        })
    }

    pub async fn check(&self) {
        let Some(workspace) = &self.workspace else {
            return;
        };
        if !workspace.has_checkout() {
            return;
        }
        let root = workspace.dir();
        let fingerprint = overlay::fingerprint(root, &self.overlay_path);
        let seen = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .seen;
        if fingerprint == seen {
            return;
        }
        let candidate = overlay::apply(&self.base, Some(root), &self.overlay_path);
        let error = match candidate.state {
            OverlayState::Invalid(error) => Some(error),
            _ => None,
        };
        {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.seen = fingerprint;
            pending.error.clone_from(&error);
        }
        match error {
            Some(error) => {
                eprintln!("agent-host: updated workspace overlay rejected: {error}");
                self.notify_once(error).await;
            }
            None if fingerprint != self.applied => {
                eprintln!("agent-host: workspace overlay changed; restarting when idle");
                self.restart_pending.store(true, Ordering::SeqCst);
            }
            None => {}
        }
    }

    pub async fn run(
        self: Arc<Self>,
        busy_turns: impl Fn() -> usize + Send + 'static,
        policy: RestartPolicy,
        stop: CancellationToken,
    ) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let interval = workspace.refresh_interval();
        let mut next = tokio::time::Instant::now() + interval;
        let mut waiting_since: Option<tokio::time::Instant> = None;
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep_until(next) => {
                    let _ = workspace.sync().await;
                    next = tokio::time::Instant::now() + interval;
                }
                () = tokio::time::sleep(policy.poll) => {}
            }
            self.check().await;
            if !self.restart_pending.load(Ordering::SeqCst) {
                continue;
            }
            let since = *waiting_since.get_or_insert_with(tokio::time::Instant::now);
            let busy = busy_turns();
            let waited = since.elapsed();
            if busy == 0 {
                eprintln!("agent-host: restarting for the workspace overlay: no turns in flight");
            } else if waited >= policy.wait_limit {
                eprintln!(
                    "agent-host: restarting for the workspace overlay: {busy} turns still in flight after {}s",
                    waited.as_secs()
                );
            } else {
                continue;
            }
            self.restart.cancel();
            return;
        }
    }
}
