use std::collections::BTreeSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::config::InstanceConfig;
use crate::host::Host;
use crate::watch::{CHANNEL_PREFIX, ChatRef, WatchConfig};

pub const POLL: Duration = Duration::from_secs(10);
pub const IDLE_WAIT_LIMIT: Duration = Duration::from_secs(600);
const WATCHES_KEY: &str = "watches";
const CHAT_KEY: &str = "chat";
const ALERTS_KEY: &str = "alerts";
const TELEGRAM_CHAT_KEY: &str = "telegram_chat";

#[derive(Clone, Debug)]
pub enum Decision {
    Unchanged,
    Live {
        watches: Vec<WatchConfig>,
        alerts_chat: Option<ChatRef>,
    },
    Restart(String),
    Invalid(String),
}

struct Loaded {
    revision: String,
    text: String,
    files: Result<u64, String>,
    loaded_at: Option<i64>,
    checked_at: Option<i64>,
    error: Option<String>,
    rejected: Option<(String, Result<u64, String>)>,
    restart_pending: Option<String>,
}

pub struct ConfigReload {
    host: Arc<Host>,
    path: PathBuf,
    clock: crate::watch::Clock,
    loaded: Mutex<Loaded>,
    restart: CancellationToken,
}

#[must_use]
pub fn revision(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn prompt_files(config: &InstanceConfig, dir: &Path) -> Vec<PathBuf> {
    let skills = config
        .skills
        .dir
        .iter()
        .flat_map(|skills| {
            config
                .skills
                .enabled
                .iter()
                .map(|name| skills.join(name).join("SKILL.md"))
        })
        .filter(|path| path.exists());
    std::iter::once(config.persona_file.clone())
        .chain(config.context_files.iter().cloned())
        .chain(config.channels.values().flat_map(|channel| {
            channel
                .prompt_file
                .iter()
                .chain(&channel.extra_prompt_files)
                .cloned()
        }))
        .chain(
            config
                .agents
                .iter()
                .filter_map(|agents| agents.names_file.clone()),
        )
        .chain(skills)
        .filter(|path| path.starts_with(dir))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn files_revision(config: &InstanceConfig, dir: &Path) -> Result<u64, String> {
    let mut hasher = DefaultHasher::new();
    for path in prompt_files(config, dir) {
        path.hash(&mut hasher);
        std::fs::read(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?
            .hash(&mut hasher);
    }
    Ok(hasher.finish())
}

fn tree_without_watches(text: &str) -> Option<Value> {
    let mut tree: Value = serde_saphyr::from_str(text).ok()?;
    if let Value::Object(map) = &mut tree {
        map.remove(WATCHES_KEY);
        if let Some(Value::Object(alerts)) = map
            .get_mut(CHAT_KEY)
            .and_then(|chat| chat.get_mut(ALERTS_KEY))
        {
            alerts.remove(TELEGRAM_CHAT_KEY);
        }
    }
    Some(tree)
}

fn watch_channels(config: &InstanceConfig) -> String {
    config
        .channels
        .iter()
        .filter(|(name, _)| name.starts_with(CHANNEL_PREFIX))
        .map(|(name, channel)| format!("{name}={channel:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn ids(watches: &[WatchConfig]) -> Vec<&str> {
    watches.iter().map(|watch| watch.id.as_str()).collect()
}

fn sessions(watches: &[WatchConfig]) -> Vec<String> {
    watches.iter().map(WatchConfig::session).collect()
}

#[must_use]
pub fn decide(
    running: &InstanceConfig,
    old_text: &str,
    new_text: &str,
    candidate: Result<InstanceConfig, String>,
) -> Decision {
    if old_text == new_text {
        return Decision::Unchanged;
    }
    let candidate = match candidate {
        Ok(candidate) => candidate,
        Err(error) => return Decision::Invalid(error),
    };
    if tree_without_watches(old_text) != tree_without_watches(new_text) {
        return Decision::Restart("instance settings outside watches changed".into());
    }
    if ids(&running.watches) != ids(&candidate.watches) {
        return Decision::Restart("watches were added or removed".into());
    }
    if sessions(&running.watches) != sessions(&candidate.watches) {
        return Decision::Restart("watch sessions changed".into());
    }
    if watch_channels(running) != watch_channels(&candidate) {
        return Decision::Restart("watch channels, models or tools changed".into());
    }
    let alerts_chat = candidate
        .chat
        .alerts
        .as_ref()
        .and_then(|alerts| alerts.telegram_chat.clone());
    Decision::Live {
        watches: candidate.watches,
        alerts_chat,
    }
}

fn config_dir(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new("/"))
}

impl ConfigReload {
    #[must_use]
    pub fn new(
        host: Arc<Host>,
        path: PathBuf,
        clock: crate::watch::Clock,
        restart: CancellationToken,
    ) -> Arc<Self> {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let now = clock();
        let files = files_revision(&host.config, config_dir(&path));
        Arc::new(Self {
            host,
            path,
            loaded: Mutex::new(Loaded {
                revision: revision(&text),
                text,
                files,
                loaded_at: Some(now),
                checked_at: Some(now),
                error: None,
                rejected: None,
                restart_pending: None,
            }),
            clock,
            restart,
        })
    }

    fn candidate(&self) -> Result<InstanceConfig, String> {
        let base = InstanceConfig::load(&self.path).map_err(|error| error.to_string())?;
        match &self.host.runtime {
            Some(runtime) => runtime.candidate(base),
            None => Ok(base),
        }
    }

    pub fn check(&self) -> Decision {
        let now = (self.clock)();
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Decision::Unchanged;
        };
        let files = files_revision(&self.host.config, config_dir(&self.path));
        let (old_text, old_files) = {
            let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
            loaded.checked_at = Some(now);
            if loaded.text == text && loaded.files == files {
                loaded.error = None;
                loaded.rejected = None;
                return Decision::Unchanged;
            }
            let seen = (text.clone(), files.clone());
            if loaded.rejected.as_ref() == Some(&seen) {
                return Decision::Unchanged;
            }
            (loaded.text.clone(), loaded.files.clone())
        };
        let candidate = self.candidate();
        let decision = if files == old_files {
            decide(&self.host.config, &old_text, &text, candidate)
        } else {
            match files.clone().and(candidate) {
                Ok(_) => Decision::Restart("prompt or skill files changed".into()),
                Err(error) => Decision::Invalid(error),
            }
        };
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        match &decision {
            Decision::Unchanged | Decision::Live { .. } => {
                loaded.revision = revision(&text);
                loaded.text = text;
                loaded.loaded_at = Some(now);
                loaded.error = None;
                loaded.rejected = None;
            }
            Decision::Invalid(error) => {
                loaded.error = Some(error.clone());
                loaded.rejected = Some((text, files));
            }
            Decision::Restart(reason) => {
                loaded.error = None;
                loaded.restart_pending = Some(reason.clone());
            }
        }
        drop(loaded);
        if let Decision::Live {
            watches: next,
            alerts_chat,
        } = &decision
        {
            if let Some(watches) = self.host.watches.get() {
                watches.replace(next.clone());
                let checked = Arc::clone(watches);
                tokio::spawn(async move { checked.check_targets().await });
            }
            if let Some(alerts) = self.host.alerts.get()
                && alerts.target() != *alerts_chat
            {
                alerts.set_target(alerts_chat.clone());
                let checked = Arc::clone(alerts);
                tokio::spawn(async move { checked.check().await });
            }
        }
        let event = match &decision {
            Decision::Unchanged => return decision,
            Decision::Live { .. } => json!({ "event": "config_reloaded", "scope": "live" }),
            Decision::Restart(reason) => {
                json!({ "event": "config_restart_pending", "reason": reason })
            }
            Decision::Invalid(error) => {
                json!({ "event": "config_reload_rejected", "error": error })
            }
        };
        eprintln!("{event}");
        decision
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = |millis: Option<i64>| {
            millis
                .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
                .map(|stamp| stamp.to_string())
        };
        json!({
            "revision": loaded.revision,
            "loaded_at": stamp(loaded.loaded_at),
            "checked_at": stamp(loaded.checked_at),
            "error": loaded.error,
            "restart_pending": loaded.restart_pending,
        })
    }

    fn restart_pending(&self) -> bool {
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .restart_pending
            .is_some()
    }

    pub async fn run(self: Arc<Self>, stop: CancellationToken) {
        let busy = self.host.busy_turns();
        let mut waiting_since: Option<tokio::time::Instant> = None;
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(POLL) => {}
            }
            if !self.restart_pending() {
                let _decision = self.check();
            }
            if !self.restart_pending() {
                continue;
            }
            let since = *waiting_since.get_or_insert_with(tokio::time::Instant::now);
            if busy() == 0 || since.elapsed() >= IDLE_WAIT_LIMIT {
                eprintln!("{}", json!({ "event": "config_restart" }));
                self.restart.cancel();
                return;
            }
        }
    }
}
