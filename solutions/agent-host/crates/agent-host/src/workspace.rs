use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::process::Command;

use crate::config::{WorkspaceConfig, check_url, workspace_dir};

pub const ASKPASS_MODE_ENV: &str = "AGENT_HOST_ASKPASS";
pub const ASKPASS_USER_ENV: &str = "AGENT_HOST_ASKPASS_USER";
pub const ASKPASS_TOKEN_ENV: &str = "AGENT_HOST_ASKPASS_TOKEN";
const REMOTE_REF: &str = "refs/remotes/workspace/head";
const ERROR_TAIL_BYTES: usize = 600;
const REDACTED: &str = "[redacted]";

#[derive(Clone, Debug, Default)]
struct SyncState {
    commit: Option<String>,
    synced_at: Option<SystemTime>,
    checked: Option<Instant>,
    error: Option<String>,
}

pub struct Workspace {
    config: WorkspaceConfig,
    dir: PathBuf,
    git_home: PathBuf,
    url: String,
    token: Option<String>,
    askpass: PathBuf,
    state: Mutex<SyncState>,
    lock: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Workspace")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

#[must_use]
pub fn askpass_answer(prompt: &str, user: &str, token: &str) -> String {
    if prompt
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("username")
    {
        user.to_owned()
    } else {
        token.to_owned()
    }
}

#[must_use]
pub fn askpass_requested() -> bool {
    std::env::var_os(ASKPASS_MODE_ENV).is_some()
}

#[must_use]
pub fn askpass_reply() -> String {
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let user = std::env::var(ASKPASS_USER_ENV).unwrap_or_default();
    let token = std::env::var(ASKPASS_TOKEN_ENV).unwrap_or_default();
    askpass_answer(&prompt, &user, &token)
}

impl Workspace {
    pub fn from_env(config: &WorkspaceConfig, state_dir: &Path) -> Result<Self, String> {
        let url = std::env::var(&config.url_env)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if url.is_empty() {
            return Err(format!("{} is not set", config.url_env));
        }
        let token = config
            .token_env
            .as_deref()
            .and_then(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let askpass = std::env::current_exe().map_err(|error| error.to_string())?;
        let config = WorkspaceConfig {
            branch: config.resolved_branch()?,
            ..config.clone()
        };
        Self::new(&config, state_dir, url, token, askpass)
    }

    pub fn new(
        config: &WorkspaceConfig,
        state_dir: &Path,
        url: String,
        token: Option<String>,
        askpass: PathBuf,
    ) -> Result<Self, String> {
        check_url(&url, &["https", "http", "file"])
            .map_err(|error| format!("workspace URL: {error}"))?;
        Ok(Self {
            config: config.clone(),
            dir: workspace_dir(state_dir),
            git_home: state_dir.join("git-home"),
            url,
            token,
            askpass,
            state: Mutex::default(),
            lock: tokio::sync::Mutex::new(()),
        })
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[must_use]
    pub fn overlay_path(&self) -> PathBuf {
        self.dir.join(&self.config.overlay)
    }

    #[must_use]
    pub const fn refresh_interval(&self) -> Duration {
        Duration::from_secs(self.config.refresh_interval_s)
    }

    #[must_use]
    pub fn has_checkout(&self) -> bool {
        let git = self.dir.join(".git");
        git.join(REMOTE_REF).is_file()
            || std::fs::read_to_string(git.join("packed-refs"))
                .is_ok_and(|refs| refs.lines().any(|line| line.ends_with(REMOTE_REF)))
    }

    fn has_repository(&self) -> bool {
        self.dir.join(".git").is_dir()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SyncState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let state = self.state().clone();
        let synced_at = state
            .synced_at
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_secs());
        let stale = state
            .checked
            .is_none_or(|checked| checked.elapsed().as_secs() > self.config.max_age_s);
        json!({
            "branch": self.config.branch,
            "commit": state.commit,
            "synced_at": synced_at,
            "stale": stale,
            "error": state.error,
        })
    }

    pub async fn ensure_fresh(&self) {
        let due = self
            .state()
            .checked
            .is_none_or(|checked| checked.elapsed() >= Duration::from_secs(self.config.max_age_s));
        if due {
            let _ = self.sync().await;
        }
    }

    pub async fn sync(&self) -> Result<String, String> {
        let _guard = self.lock.lock().await;
        let outcome = self.sync_locked().await;
        let mut state = self.state();
        state.checked = Some(Instant::now());
        match &outcome {
            Ok(commit) => {
                state.commit = Some(commit.clone());
                state.synced_at = Some(SystemTime::now());
                state.error = None;
            }
            Err(error) => state.error = Some(error.clone()),
        }
        drop(state);
        outcome
    }

    async fn sync_locked(&self) -> Result<String, String> {
        std::fs::create_dir_all(&self.git_home).map_err(|error| error.to_string())?;
        if !self.has_repository() {
            std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
            self.git(&["init", "-q", "."]).await?;
        }
        let refspec = format!("+refs/heads/{}:{REMOTE_REF}", self.config.branch);
        self.git(&[
            "fetch",
            "-q",
            "--depth",
            "1",
            "--no-tags",
            "--no-recurse-submodules",
            &self.url,
            &refspec,
        ])
        .await?;
        self.git(&["reset", "-q", "--hard", REMOTE_REF]).await?;
        self.git(&["clean", "-q", "-ffdx"]).await?;
        let commit = self.git(&["rev-parse", "HEAD"]).await?;
        Ok(commit.trim().to_owned())
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.config.git);
        command
            .args([
                "-c",
                "credential.helper=",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "protocol.ext.allow=never",
            ])
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", &self.git_home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", &self.askpass)
            .env(ASKPASS_MODE_ENV, "1")
            .env(ASKPASS_USER_ENV, &self.config.username)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for name in ["PATH", "TZ", "SSL_CERT_FILE"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        if let Some(token) = &self.token {
            command.env(ASKPASS_TOKEN_ENV, token);
        }
        command
    }

    async fn git(&self, args: &[&str]) -> Result<String, String> {
        let verb = args.first().copied().unwrap_or("git");
        let timeout = Duration::from_secs(self.config.git_timeout_s);
        let output = tokio::time::timeout(timeout, self.command(args).output())
            .await
            .map_err(|_| format!("git {verb} timed out"))?
            .map_err(|error| format!("git {verb}: {error}"))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "git {verb} failed ({}): {}",
            output.status,
            self.redact(tail(stderr.trim()))
        ))
    }

    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        match &self.token {
            Some(token) if !token.is_empty() => text.replace(token.as_str(), REDACTED),
            _ => text.to_owned(),
        }
    }
}

fn tail(text: &str) -> &str {
    if text.len() <= ERROR_TAIL_BYTES {
        return text;
    }
    let mut start = text.len() - ERROR_TAIL_BYTES;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn askpass_answers_username_then_token() {
        assert_eq!(
            askpass_answer("Username for 'https://example.com': ", "git", "t0k"),
            "git"
        );
        assert_eq!(
            askpass_answer("Password for 'https://git@example.com': ", "git", "t0k"),
            "t0k"
        );
    }

    #[test]
    fn refuses_credentials_in_the_url() {
        let config: WorkspaceConfig =
            serde_saphyr::from_str("url_env: WS_URL\nbranch: main\n").unwrap();
        let result = Workspace::new(
            &config,
            Path::new("/srv"),
            "https://user:secret@example.com/ws-repo.git".into(),
            None,
            PathBuf::from("/bin/true"),
        );
        assert!(result.unwrap_err().contains("credentials"));
    }

    #[test]
    fn redacts_the_token_from_messages() {
        let config: WorkspaceConfig = serde_saphyr::from_str("url_env: WS_URL\n").unwrap();
        let workspace = Workspace::new(
            &config,
            Path::new("/srv"),
            "https://example.com/ws-repo.git".into(),
            Some("s3cr3t-token".into()),
            PathBuf::from("/bin/true"),
        )
        .unwrap();
        assert_eq!(
            workspace.redact("fatal: bad s3cr3t-token here"),
            "fatal: bad [redacted] here"
        );
    }
}
