use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::ChildStdin;
use tokio::sync::{broadcast, mpsc};

use crate::config::InstanceConfig;
use crate::process;
use crate::runner::{McpAuth, RunnerError};

pub const ALERT_BUFFER: usize = 16;
pub const FLOW_TIMEOUT: Duration = Duration::from_secs(900);
const READ_CHUNK: usize = 4096;
const CLI_ALERT_KEY: &str = "cli";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthAlert {
    Cli,
    Mcp(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStatus {
    Ok,
    Required,
    Unknown,
}

pub struct LoginState {
    file: Option<PathBuf>,
    failed_at: Mutex<Option<SystemTime>>,
    mcp: Mutex<BTreeMap<String, McpAuth>>,
    alerted: Mutex<BTreeSet<String>>,
    alerts: broadcast::Sender<AuthAlert>,
}

impl LoginState {
    #[must_use]
    pub fn new(config: &InstanceConfig) -> Self {
        Self::with_file(config.login().map(|login| login.credentials_file.clone()))
    }

    #[must_use]
    pub fn with_file(file: Option<PathBuf>) -> Self {
        let (alerts, _) = broadcast::channel(ALERT_BUFFER);
        Self {
            file,
            failed_at: Mutex::new(None),
            mcp: Mutex::new(BTreeMap::new()),
            alerted: Mutex::new(BTreeSet::new()),
            alerts,
        }
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<AuthAlert> {
        self.alerts.subscribe()
    }

    #[must_use]
    pub fn status(&self) -> LoginStatus {
        let Some(file) = &self.file else {
            return LoginStatus::Unknown;
        };
        let Ok(modified) = std::fs::metadata(file).and_then(|meta| meta.modified()) else {
            return LoginStatus::Required;
        };
        let failed_at = *self
            .failed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match failed_at {
            Some(failed) if modified <= failed => LoginStatus::Required,
            _ => {
                self.rearm(CLI_ALERT_KEY);
                LoginStatus::Ok
            }
        }
    }

    pub fn auth_failed(&self) {
        *self
            .failed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(SystemTime::now());
        self.alert_once(CLI_ALERT_KEY, AuthAlert::Cli);
    }

    pub fn turn_completed(&self) {
        *self
            .failed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.rearm(CLI_ALERT_KEY);
    }

    pub fn mcp_status(&self, server: &str, status: McpAuth) {
        self.mcp
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(server.to_owned(), status);
        let key = mcp_alert_key(server);
        match status {
            McpAuth::NeedsAuth => self.alert_once(&key, AuthAlert::Mcp(server.to_owned())),
            McpAuth::Connected => self.rearm(&key),
            McpAuth::Failed => {}
        }
    }

    #[must_use]
    pub fn mcp(&self) -> BTreeMap<String, McpAuth> {
        self.mcp
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn report(&self) -> Value {
        json!({ "cli": self.status(), "mcp": self.mcp() })
    }

    fn alert_once(&self, key: &str, alert: AuthAlert) {
        let fresh = self
            .alerted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned());
        if fresh {
            let _ = self.alerts.send(alert);
        }
    }

    fn rearm(&self, key: &str) {
        self.alerted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

fn mcp_alert_key(server: &str) -> String {
    format!("mcp:{server}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowOutput {
    Text(String),
    Finished(bool),
}

pub struct LoginFlow {
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
}

impl LoginFlow {
    pub fn spawn(
        config: &InstanceConfig,
        groups: &[Vec<String>],
        timeout: Duration,
    ) -> Result<(Self, mpsc::UnboundedReceiver<FlowOutput>), RunnerError> {
        let Some(process_config) = config.process() else {
            return Err(RunnerError::Config("this instance runs no CLI".into()));
        };
        crate::isolation::prepare(config)?;
        let args = process::expand(groups, &interactive_vars(config));
        let mut command = process::login_command(process_config, &args, &config.state_dir);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let (sender, receiver) = mpsc::unbounded_channel();
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn AsyncRead + Unpin + Send>),
            child
                .stderr
                .take()
                .map(|err| Box::new(err) as Box<dyn AsyncRead + Unpin + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|reader| tokio::spawn(forward(reader, sender.clone())))
        .collect();
        let stdin = child.stdin.take();
        tokio::spawn(async move {
            let success = match tokio::time::timeout(timeout, child.wait()).await {
                Ok(Ok(status)) => status.success(),
                Ok(Err(_)) => false,
                Err(_) => {
                    let _ = child.kill().await;
                    false
                }
            };
            for reader in readers {
                let _ = reader.await;
            }
            let _ = sender.send(FlowOutput::Finished(success));
        });
        Ok((
            Self {
                stdin: tokio::sync::Mutex::new(stdin),
            },
            receiver,
        ))
    }

    pub async fn answer(&self, line: &str) -> bool {
        let mut stdin = self.stdin.lock().await;
        let Some(pipe) = stdin.as_mut() else {
            return false;
        };
        let written = pipe
            .write_all(format!("{}\n", line.trim()).as_bytes())
            .await
            .is_ok()
            && pipe.flush().await.is_ok();
        drop(stdin);
        written
    }
}

async fn forward(
    mut reader: Box<dyn AsyncRead + Unpin + Send>,
    sender: mpsc::UnboundedSender<FlowOutput>,
) {
    let mut buffer = vec![0u8; READ_CHUNK];
    while let Ok(read) = reader.read(&mut buffer).await {
        if read == 0 {
            return;
        }
        let text = strip_terminal_codes(&String::from_utf8_lossy(&buffer[..read]));
        if !text.trim().is_empty() && sender.send(FlowOutput::Text(text)).is_err() {
            return;
        }
    }
}

#[must_use]
pub fn strip_terminal_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(current) = chars.next() {
        if current != '\u{1b}' {
            if current == '\n' || current == '\t' || !current.is_control() {
                out.push(current);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' || (next == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn interactive_vars(config: &InstanceConfig) -> BTreeMap<&'static str, String> {
    [
        ("instance", config.instance.clone()),
        ("state_dir", config.state_dir.to_string_lossy().into_owned()),
    ]
    .into_iter()
    .collect()
}

pub fn command(config: &InstanceConfig) -> Result<tokio::process::Command, RunnerError> {
    let (Some(login), Some(process_config)) = (config.login(), config.process()) else {
        return Err(RunnerError::Config(
            "this instance has no login block".into(),
        ));
    };
    crate::isolation::prepare(config)?;
    let args = process::expand(&login.args, &interactive_vars(config));
    Ok(process::interactive_command(
        process_config,
        &args,
        &config.state_dir,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn config(credentials: &Path, state: &Path) -> InstanceConfig {
        let text = format!(
            "
instance: work
state_dir: {state}
persona_file: persona.md
channels:
  chat: {{}}
runner:
  kind: cli-stream
  args:
    base: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  login:
    args: [[\"login\"]]
    credentials_file: {credentials}
  process:
    program: /bin/cli
    env:
      HOME: {state}/home
      CLI_CONFIG: {state}/cli
",
            state = state.display(),
            credentials = credentials.display(),
        );
        InstanceConfig::parse(&text, Path::new("/")).unwrap()
    }

    #[test]
    fn status_follows_the_credentials_file_and_auth_failures() {
        let dir = tempfile::tempdir().unwrap();
        let credentials = dir.path().join("cli/creds.json");
        let state = LoginState::new(&config(&credentials, dir.path()));
        assert_eq!(state.status(), LoginStatus::Required);
        std::fs::create_dir_all(credentials.parent().unwrap()).unwrap();
        std::fs::write(&credentials, "{}").unwrap();
        assert_eq!(state.status(), LoginStatus::Ok);
        state.auth_failed();
        assert_eq!(state.status(), LoginStatus::Required);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&credentials, "{\"new\":true}").unwrap();
        assert_eq!(state.status(), LoginStatus::Ok);
    }

    #[test]
    fn alerts_fire_once_until_the_state_recovers() {
        let state = LoginState::with_file(None);
        let mut alerts = state.subscribe();
        state.auth_failed();
        state.auth_failed();
        state.mcp_status("home", McpAuth::NeedsAuth);
        state.mcp_status("home", McpAuth::NeedsAuth);
        state.mcp_status("home", McpAuth::Connected);
        state.mcp_status("home", McpAuth::NeedsAuth);
        let mut seen = Vec::new();
        while let Ok(alert) = alerts.try_recv() {
            seen.push(alert);
        }
        assert_eq!(
            seen,
            [
                AuthAlert::Cli,
                AuthAlert::Mcp("home".into()),
                AuthAlert::Mcp("home".into())
            ]
        );
        assert_eq!(state.report()["mcp"]["home"], "needs_auth");
    }

    #[test]
    fn terminal_codes_are_removed() {
        assert_eq!(
            strip_terminal_codes(
                "\u{1b}[1mcode\u{1b}[0m \u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{7}\r\n"
            ),
            "code link\n"
        );
    }

    #[test]
    fn credentials_must_live_in_the_cli_configuration_directory() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("home/creds.json");
        let text = std::panic::catch_unwind(|| config(&outside, dir.path()));
        assert!(text.is_err());
    }
}
