use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use agent_work::{
    AgentChoice, AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError,
    WorkFuture, WorkList, WorkResult, WorkStatus,
};
use hub_connector::channels::{Channels, Endpoint, RelayDialers, StreamOf, TcpDialers};
use hub_connector::session::{CallError, Session};
use hub_protocol::channel::guard_frame::Response as Answer;
use hub_protocol::channel::task_response::Response;
use hub_protocol::channel::{
    GetTaskResult, GetTaskStatus, ListTargets, StopTask, TaskRequest, TaskResponse,
};
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::failure::Failure;
use crate::state::{HubState, StateError};
use crate::wire;

const CALL_LIMIT: Duration = Duration::from_secs(35);
const MAX_CALLS: usize = 4;

pub type Describe = fn(Failure) -> &'static str;

pub struct HubWork<D: RelayDialers = TcpDialers> {
    channels: Channels<D>,
    endpoint: Endpoint,
    describe: Describe,
    idle: Mutex<Option<Session<StreamOf<D>>>>,
    calls: Semaphore,
}

impl HubWork {
    pub fn open(state: &HubState, describe: Describe) -> Result<Self, StateError> {
        Ok(Self::new(state.channels()?, state.endpoint()?, describe))
    }
}

impl<D: RelayDialers> HubWork<D> {
    #[must_use]
    pub fn new(channels: Channels<D>, endpoint: Endpoint, describe: Describe) -> Self {
        Self {
            channels,
            endpoint,
            describe,
            idle: Mutex::new(None),
            calls: Semaphore::new(MAX_CALLS),
        }
    }

    fn idle_session(&self) -> Option<Session<StreamOf<D>>> {
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn keep(&self, session: Session<StreamOf<D>>) {
        *self.idle.lock().unwrap_or_else(PoisonError::into_inner) = Some(session);
    }

    async fn call(&self, request: TaskRequest) -> Result<Response, Failure> {
        let _permit = self.calls.try_acquire().map_err(|_| Failure::Busy)?;
        if let Some(session) = self.idle_session() {
            match self.exchange(session, request.clone()).await {
                Err(CallError::Interrupted) => {}
                answer => return wire::answer(answer?),
            }
        }
        let session = self.channels.session(&self.endpoint).await?;
        wire::answer(self.exchange(session, request).await?)
    }

    async fn exchange(
        &self,
        mut session: Session<StreamOf<D>>,
        request: TaskRequest,
    ) -> Result<TaskResponse, CallError> {
        let Answer::Task(answer) = session.call_within(request, CALL_LIMIT).await? else {
            return Err(CallError::Protocol);
        };
        self.keep(session);
        Ok(*answer)
    }

    fn reported<T>(&self, call: &'static str, result: Result<T, Failure>) -> Result<T, WorkError> {
        result.map_err(|failure| {
            tracing::warn!(call, code = failure.code(), "the hub call failed");
            WorkError::new(failure.code(), (self.describe)(failure))
        })
    }

    async fn try_start(&self, start: StartWork) -> Result<Started, Failure> {
        if start.agent != AgentChoice::default() {
            return Err(Failure::AgentChosenByNode);
        }
        let alias = start.target.ok_or(Failure::TargetNeeded)?;
        let request = wire::start(alias, start.text, start.idempotency_key)?;
        wire::started(self.call(request).await?)
    }

    async fn try_status(&self, id: &str) -> Result<WorkStatus, Failure> {
        let request = GetTaskStatus {
            task_id: wire::task_id(id)?,
            ..GetTaskStatus::default()
        };
        wire::status(self.call(wire::request(request)).await?, id)
    }

    async fn try_result(&self, id: &str, after: i64) -> Result<WorkResult, Failure> {
        let request = GetTaskResult {
            task_id: wire::task_id(id)?,
            after_turn: u64::try_from(after).unwrap_or_default(),
            ..GetTaskResult::default()
        };
        wire::result(self.call(wire::request(request)).await?, id)
    }

    async fn try_list(&self, query: ListWork) -> Result<Value, Failure> {
        let answer = self.call(wire::list(query)).await?;
        wire::listed(answer, query, SystemTime::now())
    }

    async fn try_send(&self, send: SendWork) -> Result<Sent, Failure> {
        let request = wire::send(&send.id, send.text, send.idempotency_key)?;
        wire::sent(self.call(request).await?, &send.id)
    }

    async fn try_stop(&self, id: &str) -> Result<Value, Failure> {
        let request = StopTask {
            task_id: wire::task_id(id)?,
            ..StopTask::default()
        };
        let stopped = wire::status(self.call(wire::request(request)).await?, id)?;
        Ok(stopped.detail)
    }
}

impl<D: RelayDialers> AgentWork for HubWork<D> {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        Box::pin(async move {
            let answer = self.call(wire::request(ListTargets::default())).await;
            self.reported("targets", answer.and_then(wire::targets))
        })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(async move { self.reported("start", self.try_start(request).await) })
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move { self.reported("status", self.try_status(id).await) })
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move { self.reported("result", self.try_result(id, after).await) })
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move { self.reported("send", self.try_send(request).await) })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move { self.reported("stop", self.try_stop(id).await) })
    }
}

impl<D: RelayDialers> WorkList for HubWork<D> {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value> {
        Box::pin(async move { self.reported("list", self.try_list(query).await) })
    }
}
