use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};

use crate::config::ProcessConfig;
use crate::runner::FailureKind;

const STDERR_TAIL_BYTES: usize = 4096;
const ALWAYS_RENDERED: [&str; 1] = ["builtin_tools"];

pub type Vars = BTreeMap<&'static str, String>;

#[must_use]
pub fn expand(groups: &[Vec<String>], vars: &BTreeMap<&str, String>) -> Vec<String> {
    let mut out = Vec::new();
    'groups: for group in groups {
        let mut expanded = Vec::with_capacity(group.len());
        for arg in group {
            match substitute(arg, vars) {
                Some(value) => expanded.push(value),
                None => continue 'groups,
            }
        }
        out.extend(expanded);
    }
    out
}

#[must_use]
pub fn variables(template: &str) -> Vec<String> {
    template
        .split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(key, _)| key)
        .filter(|key| is_variable(key))
        .map(str::to_owned)
        .collect()
}

fn is_variable(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

fn substitute(template: &str, vars: &BTreeMap<&str, String>) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        let key = &rest[start + 1..start + len];
        out.push_str(&rest[..start]);
        if is_variable(key) {
            let value = vars
                .get(key)
                .filter(|value| !value.is_empty() || ALWAYS_RENDERED.contains(&key))?;
            out.push_str(value);
        } else {
            out.push_str(&rest[start..=start + len]);
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[must_use]
pub fn command(process: &ProcessConfig, args: &[String], default_dir: &Path) -> Command {
    let mut command = interactive_command(process, args, default_dir);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    command
}

#[must_use]
pub fn interactive_command(
    process: &ProcessConfig,
    args: &[String],
    default_dir: &Path,
) -> Command {
    let mut command = login_command(process, args, default_dir);
    command.envs(&process.secret_env.0);
    command
}

#[must_use]
pub fn login_command(process: &ProcessConfig, args: &[String], default_dir: &Path) -> Command {
    let mut command = Command::new(&process.program);
    command
        .args(args)
        .env_clear()
        .current_dir(process.working_dir.as_deref().unwrap_or(default_dir));
    for name in &process.env_passthrough {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.envs(&process.env);
    command
}

#[derive(Clone)]
pub struct StderrTail {
    buffer: Arc<Mutex<Vec<u8>>>,
    closed: tokio::sync::watch::Receiver<bool>,
}

impl StderrTail {
    pub fn capture(reader: impl AsyncRead + Unpin + Send + 'static) -> Self {
        let (closed_sender, closed) = tokio::sync::watch::channel(false);
        let tail = Self {
            buffer: Arc::default(),
            closed,
        };
        let sink = Arc::clone(&tail.buffer);
        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut buffer = sink.lock().unwrap_or_else(PoisonError::into_inner);
                buffer.extend_from_slice(line.as_bytes());
                buffer.push(b'\n');
                let excess = buffer.len().saturating_sub(STDERR_TAIL_BYTES);
                buffer.drain(..excess);
            }
            let _ = closed_sender.send(true);
        });
        tail
    }

    #[must_use]
    pub fn text(&self) -> String {
        let buffer = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&buffer).trim().to_owned()
    }

    pub async fn final_text(&self, grace: Duration) -> String {
        let mut closed = self.closed.clone();
        let _ = tokio::time::timeout(grace, closed.wait_for(|closed| *closed)).await;
        self.text()
    }
}

pub fn signal_group(child: &Child, signal: libc::c_int) {
    if let Some(pid) = child.id().and_then(|pid| libc::pid_t::try_from(pid).ok()) {
        // SAFETY: kill(2) on our own child's process group has no memory-safety preconditions.
        unsafe {
            libc::kill(-pid, signal);
        }
    }
}

pub async fn stop(child: &mut Child, grace: Duration) {
    signal_group(child, libc::SIGINT);
    if tokio::time::timeout(grace, child.wait()).await.is_err() {
        signal_group(child, libc::SIGKILL);
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

const RATE_LIMIT_PHRASES: [&str; 5] = [
    "rate limit",
    "rate_limit",
    "usage limit",
    "too many requests",
    "quota",
];
const AUTH_PHRASES: [&str; 11] = [
    "authentication",
    "failed to authenticate",
    "not authenticated",
    "unauthorized",
    "api key",
    "run /login",
    "run login",
    "not logged in",
    "invalid credentials",
    "expired token",
    "token has expired",
];

fn has_status(message: &str, status: &str) -> bool {
    message
        .split(|character: char| !(character.is_alphanumeric() || matches!(character, '-' | '_')))
        .any(|word| word == status)
}

#[must_use]
pub fn classify(message: &str) -> FailureKind {
    let lower = message.to_lowercase();
    let any = |phrases: &[&str]| phrases.iter().any(|phrase| lower.contains(phrase));
    if any(&RATE_LIMIT_PHRASES) || has_status(&lower, "429") {
        FailureKind::RateLimited
    } else if any(&AUTH_PHRASES) || has_status(&lower, "401") {
        FailureKind::Auth
    } else {
        FailureKind::Agent
    }
}

pub struct AgentProcess {
    pub child: Child,
    pub stdin: Option<tokio::process::ChildStdin>,
    pub lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    pub stderr: StderrTail,
    pub last_used: tokio::time::Instant,
    pub reusable: bool,
}

impl AgentProcess {
    pub fn spawn(mut command: Command) -> std::io::Result<Self> {
        let mut child = command.spawn()?;
        let missing = || std::io::Error::other("child stdio is not piped");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = StderrTail::capture(child.stderr.take().ok_or_else(missing)?);
        Ok(Self {
            child,
            stdin: Some(stdin),
            lines: BufReader::new(stdout).lines(),
            stderr,
            last_used: tokio::time::Instant::now(),
            reusable: true,
        })
    }

    pub async fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        stdin.write_all(line.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await
    }

    pub async fn send_and_close(&mut self, text: &str) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        if let Some(mut stdin) = self.stdin.take() {
            stdin.write_all(text.as_bytes()).await?;
            stdin.flush().await?;
        }
        Ok(())
    }

    pub async fn stop(mut self, grace: Duration) {
        stop(&mut self.child, grace).await;
    }

    pub async fn exit_failure(mut self, grace: Duration) -> crate::runner::Event {
        let status = tokio::time::timeout(grace, self.child.wait()).await;
        let tail = self.stderr.final_text(grace).await;
        let status = match status {
            Ok(Ok(status)) => status.to_string(),
            _ => "unknown status".to_owned(),
        };
        let kind = match classify(&tail) {
            FailureKind::Agent => FailureKind::Crash,
            kind => kind,
        };
        crate::runner::Event::failed(kind, format!("agent process ended ({status}): {tail}"))
    }
}

pub struct WarmPool {
    processes:
        tokio::sync::Mutex<std::collections::HashMap<crate::runner::SessionId, AgentProcess>>,
    idle: Duration,
    grace: Duration,
}

impl WarmPool {
    #[must_use]
    pub fn new(idle: Duration, grace: Duration) -> Arc<Self> {
        let pool = Arc::new(Self {
            processes: tokio::sync::Mutex::default(),
            idle,
            grace,
        });
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let weak = Arc::downgrade(&pool);
            let tick = (idle / 4).max(Duration::from_millis(20));
            runtime.spawn(async move {
                loop {
                    tokio::time::sleep(tick).await;
                    let Some(pool) = weak.upgrade() else {
                        return;
                    };
                    pool.reap().await;
                }
            });
        }
        pool
    }

    async fn reap(&self) {
        let expired: Vec<AgentProcess> = {
            let mut processes = self.processes.lock().await;
            let ids: Vec<_> = processes
                .iter()
                .filter(|(_, process)| process.last_used.elapsed() >= self.idle)
                .map(|(id, _)| id.clone())
                .collect();
            let expired = ids.iter().filter_map(|id| processes.remove(id)).collect();
            drop(processes);
            expired
        };
        for process in expired {
            process.stop(self.grace).await;
        }
    }

    pub async fn discard(&self, id: &crate::runner::SessionId) {
        let process = self.processes.lock().await.remove(id);
        if let Some(process) = process {
            process.stop(self.grace).await;
        }
    }

    pub async fn take(&self, id: &crate::runner::SessionId) -> Option<AgentProcess> {
        let mut process = self.processes.lock().await.remove(id)?;
        if matches!(process.child.try_wait(), Ok(None)) {
            return Some(process);
        }
        process.stop(self.grace).await;
        None
    }

    pub async fn put(&self, id: crate::runner::SessionId, mut process: AgentProcess) {
        process.last_used = tokio::time::Instant::now();
        let previous = self.processes.lock().await.insert(id, process);
        if let Some(previous) = previous {
            previous.stop(self.grace).await;
        }
    }

    pub async fn count(&self) -> usize {
        self.processes.lock().await.len()
    }

    pub async fn stop_all(&self) {
        let all: Vec<AgentProcess> = self
            .processes
            .lock()
            .await
            .drain()
            .map(|(_, p)| p)
            .collect();
        for process in all {
            process.stop(self.grace).await;
        }
    }
}

pub enum Pumped {
    Terminal(crate::runner::Event),
    Eof,
    Cancelled,
    TimedOut,
}

pub async fn pump<F>(
    process: &mut AgentProcess,
    cancel: &tokio_util::sync::CancellationToken,
    deadline: tokio::time::Instant,
    sender: &crate::runner::TurnSender,
    mut feed: F,
) -> Pumped
where
    F: FnMut(&str) -> Vec<crate::runner::Event>,
{
    loop {
        let line = tokio::select! {
            () = cancel.cancelled() => return Pumped::Cancelled,
            () = tokio::time::sleep_until(deadline) => return Pumped::TimedOut,
            line = process.lines.next_line() => line,
        };
        let Ok(Some(line)) = line else {
            return Pumped::Eof;
        };
        for event in feed(&line) {
            if event.is_terminal() {
                return Pumped::Terminal(event);
            }
            let _ = sender.send(event).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&'static str, &str)]) -> BTreeMap<&'static str, String> {
        pairs.iter().map(|(k, v)| (*k, (*v).to_owned())).collect()
    }

    #[test]
    fn groups_with_empty_placeholders_are_dropped() {
        let groups = vec![
            vec!["--allow".to_owned(), "{allowed_tools}".to_owned()],
            vec!["--model".to_owned(), "{model}".to_owned()],
            vec!["--id={session_id}".to_owned()],
            vec!["--json".to_owned(), "{\"a\":1}".to_owned()],
        ];
        let args = expand(
            &groups,
            &vars(&[("allowed_tools", ""), ("session_id", "abc")]),
        );
        assert_eq!(args, ["--id=abc", "--json", "{\"a\":1}"]);
    }

    #[test]
    fn failure_classification() {
        assert_eq!(
            classify("API Error: 429 rate limit"),
            FailureKind::RateLimited
        );
        assert_eq!(
            classify("Invalid API key, please run /login"),
            FailureKind::Auth
        );
        for message in [
            "reached max turns",
            "request req_401ab-403 failed",
            "upstream answered 403",
            "cannot open the login page of the site",
            "no credential helper configured",
        ] {
            assert_eq!(classify(message), FailureKind::Agent, "{message}");
        }
        assert_eq!(classify("API Error: 401 status"), FailureKind::Auth);
    }
}
