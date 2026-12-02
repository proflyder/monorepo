use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::sync::{Notify, mpsc};

use crate::config::InstanceConfig;
use crate::runner::{Event, Runner, RunnerError, SessionId, SessionSpec, TurnInput};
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
        match self.runner.compact(id).await {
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
        let mut stream = match self.runner.turn(id.clone(), input).await {
            Ok(stream) => stream,
            Err(RunnerError::Busy(_)) => return Err(HostError::Busy(session.to_owned())),
            Err(error) => return Err(error.into()),
        };
        self.store
            .append(session, "user", user_content, None, None)?;
        let (sender, receiver) = mpsc::channel(FORWARD_BUFFER);
        let store = Arc::clone(&self.store);
        let runner = Arc::clone(&self.runner);
        let login = Arc::clone(&self.login);
        let configured: HashSet<String> = self.config.mcp_servers.keys().cloned().collect();
        let session = session.to_owned();
        tokio::spawn(async move {
            let _mark = mark;
            while let Some(event) = stream.next().await {
                let terminal = event.is_terminal();
                match &event {
                    Event::ToolCompleted { name, ok, .. } => {
                        let status = if *ok { "ok" } else { "error" };
                        let _ = store.append(
                            &session,
                            "tool",
                            &Value::String(status.to_owned()),
                            Some(name),
                            None,
                        );
                    }
                    Event::Failed {
                        kind: crate::runner::FailureKind::Auth,
                        ..
                    } => login.auth_failed(),
                    Event::McpStatus { server, status } if configured.contains(server) => {
                        login.mcp_status(server, *status);
                    }
                    Event::Completed { text, usage } => {
                        if let Some(usage) = usage {
                            let _ = crate::compaction::record_context(
                                &store,
                                &session,
                                &crate::compaction::ContextUsage::from(usage),
                            );
                        }
                        let _ = store.append(
                            &session,
                            "assistant",
                            &Value::String(text.clone()),
                            None,
                            Some("stop"),
                        );
                    }
                    _ => {}
                }
                if terminal && let Some(handle) = runner.session(&id) {
                    let _ = store.set_handle(&session, &handle);
                }
                if sender.send(event).await.is_err() && !terminal {
                    let _ = runner.cancel(id.clone()).await;
                }
                if terminal {
                    break;
                }
            }
        });
        Ok(receiver)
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
