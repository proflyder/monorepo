use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_protocol::adapter::{GuardToAdapter, TaskCall};
use hub_protocol::channel::{DenyCode, TaskRequest, TaskResponse};
use hub_protocol::contract::ADAPTER_VERSIONS;
use hub_protocol::key::{AppId, ClientId};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::lock;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CALLS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    #[error("the adapter is not connected or does not answer")]
    Unavailable,
    #[error("the adapter has too many open calls")]
    Busy,
}

impl From<CallError> for DenyCode {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Unavailable => Self::DENY_CODE_APP_UNAVAILABLE,
            CallError::Busy => Self::DENY_CODE_LIMIT_REACHED,
        }
    }
}

#[derive(Default)]
struct State {
    outbox: Option<mpsc::Sender<GuardToAdapter>>,
    last_call: u64,
    calls: HashMap<u64, oneshot::Sender<TaskResponse>>,
}

#[derive(Default)]
pub struct AdapterLink(Mutex<State>);

struct OpenCall<'a> {
    link: &'a AdapterLink,
    id: u64,
}

impl Drop for OpenCall<'_> {
    fn drop(&mut self) {
        lock(&self.link.0).calls.remove(&self.id);
    }
}

impl AdapterLink {
    pub fn attach(&self, outbox: mpsc::Sender<GuardToAdapter>) {
        lock(&self.0).outbox = Some(outbox);
    }

    pub fn detach(&self) {
        let mut state = lock(&self.0);
        state.outbox = None;
        state.calls.clear();
    }

    pub fn answer(&self, id: u64, response: TaskResponse) {
        let waiting = lock(&self.0).calls.remove(&id);
        if let Some(waiting) = waiting {
            let _ = waiting.send(response);
        }
    }

    fn register(
        &self,
        answer: oneshot::Sender<TaskResponse>,
    ) -> Result<(u64, mpsc::Sender<GuardToAdapter>), CallError> {
        let mut state = lock(&self.0);
        let outbox = state.outbox.clone().ok_or(CallError::Unavailable)?;
        if state.calls.len() >= MAX_CALLS {
            return Err(CallError::Busy);
        }
        state.last_call += 1;
        let id = state.last_call;
        state.calls.insert(id, answer);
        drop(state);
        Ok((id, outbox))
    }

    async fn call(
        &self,
        client: &ClientId,
        request: TaskRequest,
    ) -> Result<TaskResponse, CallError> {
        let (answer, answered) = oneshot::channel();
        let (id, outbox) = self.register(answer)?;
        let _open = OpenCall { link: self, id };
        let call = GuardToAdapter {
            versions: hub_protocol::common::VersionRange::from(ADAPTER_VERSIONS).into(),
            request_id: id,
            body: TaskCall {
                client_id: client.to_string(),
                request: request.into(),
                ..TaskCall::default()
            }
            .into(),
            ..GuardToAdapter::default()
        };
        outbox.try_send(call).map_err(|_| CallError::Busy)?;
        timeout(CALL_TIMEOUT, answered)
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or(CallError::Unavailable)
    }
}

#[derive(Default)]
pub struct AdapterLinks(Mutex<BTreeMap<AppId, Arc<AdapterLink>>>);

impl AdapterLinks {
    pub async fn call(
        &self,
        app: &AppId,
        client: &ClientId,
        request: TaskRequest,
    ) -> Result<TaskResponse, CallError> {
        let link = lock(&self.0).get(app).cloned();
        link.ok_or(CallError::Unavailable)?
            .call(client, request)
            .await
    }

    pub(super) fn add(&self, app: AppId) -> Arc<AdapterLink> {
        let link = Arc::<AdapterLink>::default();
        lock(&self.0).insert(app, link.clone());
        link
    }

    pub(super) fn remove(&self, app: &AppId) {
        let link = lock(&self.0).remove(app);
        if let Some(link) = link {
            link.detach();
        }
    }
}
