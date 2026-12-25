use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_protocol::key::NodeId;
use hub_transport::link::{LinkStream, RelayLink};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use crate::lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Serve,
    Drain(Duration),
    Replaced,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    #[error("the node has no tunnel")]
    Offline,
    #[error("the node has no free stream")]
    NodeFull,
    #[error("the relay has no free stream")]
    RelayFull,
}

pub struct Session {
    node: NodeId,
    link: RelayLink,
    streams: Arc<Semaphore>,
    command: watch::Sender<Command>,
}

impl Session {
    #[must_use]
    pub const fn node(&self) -> &NodeId {
        &self.node
    }

    #[must_use]
    pub const fn link(&self) -> &RelayLink {
        &self.link
    }

    pub fn command(&self, command: Command) {
        self.command.send_replace(command);
    }

    #[must_use]
    pub fn commands(&self) -> watch::Receiver<Command> {
        let mut commands = self.command.subscribe();
        commands.mark_changed();
        commands
    }
}

#[derive(Debug)]
pub struct Route {
    pub stream: LinkStream,
    pub permits: StreamPermits,
}

#[derive(Debug)]
pub struct StreamPermits {
    _node: OwnedSemaphorePermit,
    _relay: OwnedSemaphorePermit,
    _active: Arc<()>,
}

pub struct Router {
    sessions: Mutex<HashMap<NodeId, Arc<Session>>>,
    streams: Arc<Semaphore>,
    active: Arc<()>,
    max_streams: u32,
    streams_per_node: usize,
}

impl Router {
    #[must_use]
    pub fn new(max_streams: u32, streams_per_node: u32) -> Self {
        Self {
            sessions: Mutex::default(),
            streams: Arc::new(Semaphore::new(max_streams as usize)),
            active: Arc::default(),
            max_streams,
            streams_per_node: streams_per_node as usize,
        }
    }

    pub fn attach(&self, node: NodeId, link: RelayLink) -> (Arc<Session>, bool) {
        let session = Arc::new(Session {
            node: node.clone(),
            link,
            streams: Arc::new(Semaphore::new(self.streams_per_node)),
            command: watch::Sender::new(Command::Serve),
        });
        let old = lock(&self.sessions).insert(node, session.clone());
        if let Some(old) = &old {
            old.command(Command::Replaced);
        }
        (session, old.is_some())
    }

    pub fn detach(&self, session: &Arc<Session>) {
        let mut sessions = lock(&self.sessions);
        if sessions
            .get(&session.node)
            .is_some_and(|current| Arc::ptr_eq(current, session))
        {
            sessions.remove(&session.node);
        }
    }

    pub async fn open(&self, node: &NodeId) -> Result<Route, RouteError> {
        let session = lock(&self.sessions)
            .get(node)
            .cloned()
            .ok_or(RouteError::Offline)?;
        let node_permit = session
            .streams
            .clone()
            .try_acquire_owned()
            .map_err(|_| RouteError::NodeFull)?;
        let relay_permit = self
            .streams
            .clone()
            .try_acquire_owned()
            .map_err(|_| RouteError::RelayFull)?;
        let stream = session
            .link
            .stream()
            .await
            .map_err(|_| RouteError::Offline)?;
        Ok(Route {
            stream,
            permits: StreamPermits {
                _node: node_permit,
                _relay: relay_permit,
                _active: self.active.clone(),
            },
        })
    }

    #[must_use]
    pub fn sessions(&self) -> Vec<Arc<Session>> {
        lock(&self.sessions).values().cloned().collect()
    }

    pub async fn drain(&self, grace: Duration) {
        for session in self.sessions() {
            session.command(Command::Drain(grace));
        }
        let idle = self.streams.acquire_many(self.max_streams);
        if tokio::time::timeout(grace, idle).await.is_err() {
            tracing::info!("streams were still open at the end of the drain");
        }
    }

    #[must_use]
    pub fn online(&self) -> usize {
        lock(&self.sessions).len()
    }

    #[must_use]
    pub fn active_streams(&self) -> usize {
        Arc::strong_count(&self.active) - 1
    }
}
