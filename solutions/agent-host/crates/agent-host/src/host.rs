use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::sync::{Notify, mpsc};

use crate::config::InstanceConfig;
use crate::connectors::{self, ConnectorHealth};
use crate::runner::{
    Event, FailureKind, Runner, RunnerError, SessionId, SessionSpec, TurnInput, TurnStream,
};
use crate::store::{Store, StoreError};

const FORWARD_BUFFER: usize = 256;
pub const TURN_QUEUE_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("session {0} already has an active turn")]
    Busy(String),
    #[error(transparent)]
    Runner(#[from] RunnerError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

pub struct Host {
    pub login: Arc<crate::login::LoginState>,
    pub config: Arc<InstanceConfig>,
    pub runner: Arc<dyn Runner>,
    pub store: Arc<Store>,
    pub runtime: Option<Arc<crate::runtime::Runtime>>,
    pub watches: std::sync::OnceLock<Arc<crate::watch::Watches>>,
    pub tracks: std::sync::OnceLock<Arc<crate::tracks::Tracks>>,
    pub compactor: std::sync::OnceLock<Arc<crate::compaction::Compactor>>,
    pub reload: std::sync::OnceLock<Arc<crate::reload::ConfigReload>>,
    pub alerts: std::sync::OnceLock<Arc<crate::alert_relay::AlertRelay>>,
    pub threads: std::sync::OnceLock<Arc<crate::threads::Threads>>,
    pub bb: std::sync::OnceLock<Arc<crate::bb_tools::BbTools>>,
    pub connectors: Arc<ConnectorHealth>,
    active: Arc<Mutex<HashSet<String>>>,
    released: Arc<Notify>,
    next_channel: Mutex<HashMap<String, String>>,
    hidden_context: Mutex<HashMap<(String, String), String>>,
}

struct ActiveMark {
    active: Arc<Mutex<HashSet<String>>>,
    released: Arc<Notify>,
    session: String,
}

impl Drop for ActiveMark {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session);
        self.released.notify_waiters();
    }
}

impl Host {
    #[must_use]
    pub fn new(config: Arc<InstanceConfig>, runner: Arc<dyn Runner>, store: Arc<Store>) -> Self {
        Self {
            login: Arc::new(crate::login::LoginState::new(&config)),
            connectors: Arc::new(ConnectorHealth::from_config(&config)),
            config,
            runner,
            store,
            runtime: None,
            watches: std::sync::OnceLock::new(),
            tracks: std::sync::OnceLock::new(),
            compactor: std::sync::OnceLock::new(),
            reload: std::sync::OnceLock::new(),
            alerts: std::sync::OnceLock::new(),
            threads: std::sync::OnceLock::new(),
            bb: std::sync::OnceLock::new(),
            active: Arc::default(),
            released: Arc::default(),
            next_channel: Mutex::default(),
            hidden_context: Mutex::default(),
        }
    }

    #[must_use]
    pub fn with_runtime(mut self, runtime: Arc<crate::runtime::Runtime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    pub fn busy_turns(&self) -> impl Fn() -> usize + Send + 'static {
        let active = Arc::clone(&self.active);
        move || active.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn stash_context(&self, session: &str, shown: &str, full: String) {
        self.hidden_context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((session.to_owned(), shown.trim().to_owned()), full);
    }

    #[must_use]
    pub fn take_context(&self, session: &str, shown: &str) -> Option<String> {
        self.hidden_context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(session.to_owned(), shown.trim().to_owned()))
    }

    pub fn route_next_turn(&self, session: &str, channel: &str) {
        self.next_channel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.to_owned(), channel.to_owned());
    }

    fn take_next_channel(&self, session: &str) -> Option<String> {
        self.next_channel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session)
    }

    #[must_use]
    pub fn runner_session(&self, session: &str) -> Option<SessionId> {
        self.store
            .handle(session)
            .ok()
            .flatten()
            .map(|handle| handle.id)
    }

    #[must_use]
    pub fn context(&self, session: &str) -> Option<crate::compaction::ContextUsage> {
        crate::compaction::stored_context(&self.store, session)
    }

    pub async fn compact(&self, session: &str) -> Result<bool, HostError> {
        let Some(_mark) = self.try_reserve(session) else {
            return Err(HostError::Busy(session.to_owned()));
        };
        let Some(stored) = self.store.handle(session)? else {
            return Ok(false);
        };
        let id = match self.runner.session(&stored.id) {
            Some(live) if live.established => live.id,
            None if stored.established => self.runner.resume(stored).await?.id,
            Some(_) | None => return Ok(false),
        };
        let compacted = self.runner.compact(id.clone()).await;
        if let Some(handle) = self.runner.session(&id) {
            self.store.set_handle(session, &handle)?;
        }
        match compacted {
            Ok(()) => {}
            Err(RunnerError::Busy(_)) => return Err(HostError::Busy(session.to_owned())),
            Err(error) => return Err(error.into()),
        }
        crate::compaction::reset_context(&self.store, session)?;
        Ok(true)
    }

    #[must_use]
    pub fn is_active(&self, session: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(session)
    }

    async fn ensure(&self, session: &str, channel: &str) -> Result<SessionId, HostError> {
        if let Some(stored) = self.store.handle(session)? {
            let live = self.runner.session(&stored.id);
            if live.as_ref().is_some_and(|handle| handle.established) {
                return Ok(stored.id);
            }
            if live.is_none() && stored.established {
                return Ok(self.runner.resume(stored).await?.id);
            }
        }
        let handle = self
            .runner
            .start(SessionSpec::new(session, channel))
            .await?;
        self.store.set_handle(session, &handle)?;
        Ok(handle.id)
    }

    fn mark(&self, session: &str) -> ActiveMark {
        ActiveMark {
            active: Arc::clone(&self.active),
            released: Arc::clone(&self.released),
            session: session.to_owned(),
        }
    }

    fn try_reserve(&self, session: &str) -> Option<ActiveMark> {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.to_owned())
            .then(|| self.mark(session))
    }

    async fn reserve(
        &self,
        session: &str,
        wait: std::time::Duration,
    ) -> Result<ActiveMark, HostError> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let released = self.released.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            if let Some(mark) = self.try_reserve(session) {
                return Ok(mark);
            }
            if tokio::time::timeout_at(deadline, released).await.is_err() {
                return Err(HostError::Busy(session.to_owned()));
            }
        }
    }

    pub async fn turn(
        &self,
        session: &str,
        channel: &str,
        input: TurnInput,
        user_content: &Value,
    ) -> Result<mpsc::Receiver<Event>, HostError> {
        self.turn_within(session, channel, input, user_content, TURN_QUEUE_WAIT)
            .await
    }

    pub async fn turn_within(
        &self,
        session: &str,
        channel: &str,
        mut input: TurnInput,
        user_content: &Value,
        wait: std::time::Duration,
    ) -> Result<mpsc::Receiver<Event>, HostError> {
        if input.channel.is_none() {
            input.channel = self.take_next_channel(session);
        }
        let mark = self.reserve(session, wait).await?;
        if let Some(workspace) = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.workspace())
        {
            workspace.ensure_fresh().await;
        }
        let id = self.ensure(session, channel).await?;
        let stream = match self.runner.turn(id.clone(), input.clone()).await {
            Ok(stream) => stream,
            Err(RunnerError::Busy(_)) => return Err(HostError::Busy(session.to_owned())),
            Err(error) => return Err(error.into()),
        };
        self.store
            .append(session, "user", user_content, None, None)?;
        let (sender, receiver) = mpsc::channel(FORWARD_BUFFER);
        let forward = Forward {
            store: Arc::clone(&self.store),
            runner: Arc::clone(&self.runner),
            login: Arc::clone(&self.login),
            configured: self.config.mcp_servers.keys().cloned().collect(),
            session: session.to_owned(),
            id,
            sender,
        };
        let channel = input
            .channel
            .clone()
            .filter(|name| self.config.channels.contains_key(name))
            .unwrap_or_else(|| channel.to_owned());
        if self.connectors.requires(&channel) {
            let gate = Gate {
                health: Arc::clone(&self.connectors),
                channel,
                input,
            };
            tokio::spawn(async move {
                let _mark = mark;
                gate.run(forward, stream).await;
            });
        } else {
            tokio::spawn(async move {
                let _mark = mark;
                forward.run(Vec::new(), Some(stream)).await;
            });
        }
        Ok(receiver)
    }

    pub async fn connector_signal(&self, channel: &str, text: &str) {
        let labels = self.connectors.mark_missing(channel, text);
        if labels.is_empty() {
            return;
        }
        let healed = self.connectors.try_heal();
        eprintln!(
            "agent-host: connector_missing channel={channel} groups={} source=report heal={healed}",
            labels.join(",")
        );
        if healed {
            let _ = self.runner.recycle().await;
        }
    }

    pub async fn command(
        &self,
        session: &str,
        channel: &str,
        name: &str,
        args: &str,
    ) -> Result<String, HostError> {
        let Some(_mark) = self.try_reserve(session) else {
            return Err(HostError::Busy(session.to_owned()));
        };
        let id = self.ensure(session, channel).await?;
        let outcome = self
            .runner
            .command(id.clone(), name.to_owned(), args.to_owned())
            .await;
        if let Some(handle) = self.runner.session(&id) {
            let _ = self.store.set_handle(session, &handle);
        }
        match outcome {
            Ok(text) => Ok(text),
            Err(RunnerError::Busy(_)) => Err(HostError::Busy(session.to_owned())),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn cancel(&self, session: &str) -> bool {
        let Some(id) = self.runner_session(session) else {
            return false;
        };
        self.runner.cancel(id).await.unwrap_or(false)
    }
}

struct Forward {
    store: Arc<Store>,
    runner: Arc<dyn Runner>,
    login: Arc<crate::login::LoginState>,
    configured: HashSet<String>,
    session: String,
    id: SessionId,
    sender: mpsc::Sender<Event>,
}

impl Forward {
    async fn run(&self, held: Vec<Event>, stream: Option<TurnStream>) {
        for event in held {
            if self.pass(event).await {
                return;
            }
        }
        let Some(mut stream) = stream else {
            return;
        };
        while let Some(event) = stream.next().await {
            if self.pass(event).await {
                return;
            }
        }
    }

    async fn pass(&self, event: Event) -> bool {
        let terminal = event.is_terminal();
        let session = &self.session;
        match &event {
            Event::ToolCompleted { name, ok, .. } => {
                let status = if *ok { "ok" } else { "error" };
                let _ = self.store.append(
                    session,
                    "tool",
                    &Value::String(status.to_owned()),
                    Some(name),
                    None,
                );
            }
            Event::Failed {
                kind: FailureKind::Auth,
                ..
            } => self.login.auth_failed(),
            Event::McpStatus { server, status } if self.configured.contains(server) => {
                self.login.mcp_status(server, *status);
            }
            Event::Completed { text, usage } => {
                if let Some(usage) = usage {
                    let _ = crate::compaction::record_context(
                        &self.store,
                        session,
                        &crate::compaction::ContextUsage::from(usage),
                    );
                }
                let _ = self.store.append(
                    session,
                    "assistant",
                    &Value::String(text.clone()),
                    None,
                    Some("stop"),
                );
            }
            _ => {}
        }
        if terminal && let Some(handle) = self.runner.session(&self.id) {
            let _ = self.store.set_handle(session, &handle);
        }
        if self.sender.send(event).await.is_err() && !terminal {
            let _ = self.runner.cancel(self.id.clone()).await;
        }
        terminal
    }
}

enum Probe {
    Pass(Vec<Event>, Option<TurnStream>),
    Missing(Vec<String>),
}

struct Gate {
    health: Arc<ConnectorHealth>,
    channel: String,
    input: TurnInput,
}

impl Gate {
    async fn run(self, forward: Forward, stream: TurnStream) {
        let mut stream = stream;
        let mut healed = false;
        loop {
            let labels = match self.probe(stream).await {
                Probe::Pass(held, rest) => {
                    if healed {
                        eprintln!("agent-host: connector_healed channel={}", self.channel);
                    }
                    forward.run(held, rest).await;
                    return;
                }
                Probe::Missing(labels) => labels,
            };
            let _ = forward.runner.cancel(forward.id.clone()).await;
            let retry = !healed && self.health.try_heal();
            eprintln!(
                "agent-host: connector_missing channel={} groups={} heal={retry}",
                self.channel,
                labels.join(",")
            );
            if retry {
                healed = true;
                let _ = forward.runner.recycle().await;
                match forward
                    .runner
                    .turn(forward.id.clone(), self.input.clone())
                    .await
                {
                    Ok(next) => {
                        stream = next;
                        continue;
                    }
                    Err(error) => {
                        let failed = Event::failed(FailureKind::Crash, error.to_string());
                        forward.run(vec![failed], None).await;
                        return;
                    }
                }
            }
            let failed = Event::failed(FailureKind::Agent, connectors::notice(&labels));
            forward.run(vec![failed], None).await;
            return;
        }
    }

    async fn probe(&self, mut stream: TurnStream) -> Probe {
        let mut held = Vec::new();
        while let Some(event) = stream.next().await {
            let terminal = event.is_terminal();
            if let Event::ToolsReported { tools } = &event {
                let missing = self.health.missing(&self.channel, tools);
                if !missing.is_empty() {
                    drain(stream).await;
                    return Probe::Missing(missing);
                }
                held.push(event);
                return Probe::Pass(held, Some(stream));
            }
            held.push(event);
            if terminal {
                return Probe::Pass(held, None);
            }
        }
        Probe::Pass(held, None)
    }
}

async fn drain(mut stream: TurnStream) {
    while let Some(event) = stream.next().await {
        if event.is_terminal() {
            return;
        }
    }
}
