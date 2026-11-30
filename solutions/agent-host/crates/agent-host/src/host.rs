use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::InstanceConfig;
use crate::runner::{Event, Runner, RunnerError, SessionId, SessionSpec, TurnInput};
use crate::store::{Store, StoreError};

const FORWARD_BUFFER: usize = 256;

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
    active: Arc<Mutex<HashSet<String>>>,
    next_channel: Mutex<HashMap<String, String>>,
}

struct ActiveMark {
    active: Arc<Mutex<HashSet<String>>>,
    session: String,
}

impl Drop for ActiveMark {
    fn drop(&mut self) {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.session);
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
            active: Arc::default(),
            next_channel: Mutex::default(),
        }
    }

    #[must_use]
    pub fn with_runtime(mut self, runtime: Arc<crate::runtime::Runtime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    pub fn idle_flag(&self) -> impl Fn() -> bool + Send + 'static {
        let active = Arc::clone(&self.active);
        move || {
            active
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        }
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
    pub fn runner_session(&self, session: &str) -> SessionId {
        SessionId::derive(&self.config.instance, session, 0)
    }

    #[must_use]
    pub fn is_active(&self, session: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(session)
    }

    async fn ensure(&self, session: &str, channel: &str) -> Result<SessionId, HostError> {
        let id = self.runner_session(session);
        if self.runner.session(&id).is_some() {
            return Ok(id);
        }
        if let Some(handle) = self.store.handle(session)? {
            self.runner.resume(handle).await?;
            return Ok(id);
        }
        match self.runner.start(SessionSpec::new(session, channel)).await {
            Ok(_) | Err(RunnerError::SessionExists(_)) => Ok(id),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn turn(
        &self,
        session: &str,
        channel: &str,
        mut input: TurnInput,
        user_content: &Value,
    ) -> Result<mpsc::Receiver<Event>, HostError> {
        if input.channel.is_none() {
            input.channel = self.take_next_channel(session);
        }
        let inserted = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.to_owned());
        if !inserted {
            return Err(HostError::Busy(session.to_owned()));
        }
        let mark = ActiveMark {
            active: Arc::clone(&self.active),
            session: session.to_owned(),
        };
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
                    Event::Completed { text, .. } => {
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
        let inserted = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session.to_owned());
        if !inserted {
            return Err(HostError::Busy(session.to_owned()));
        }
        let _mark = ActiveMark {
            active: Arc::clone(&self.active),
            session: session.to_owned(),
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
        self.runner
            .cancel(self.runner_session(session))
            .await
            .unwrap_or(false)
    }
}
