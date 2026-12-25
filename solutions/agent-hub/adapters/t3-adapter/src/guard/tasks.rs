use std::sync::Arc;
use std::time::Duration;

use hub_protocol::adapter::__buffa::oneof::guard_to_adapter::Body;
use hub_protocol::channel::{Denied, DenyCode, TaskResponse};
use hub_protocol::contract::ADAPTER_VERSIONS;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::task::JoinSet;
use tracing::{info, warn};

use super::{GuardSocket, Link, LinkError, TaskHandler, respond};
use crate::metrics::Metrics;
use crate::retry::Retry;

const MAX_CALLS: usize = 8;
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

type Calls = JoinSet<(u64, TaskResponse)>;

#[derive(Debug)]
pub struct TaskLink<H> {
    pub socket: GuardSocket,
    pub handler: Arc<H>,
    pub metrics: Metrics,
}

impl<H: TaskHandler> TaskLink<H> {
    pub async fn run(self) {
        let mut retry = Retry::new(FIRST_RETRY, LONGEST_RETRY);
        loop {
            let error = match self.socket.dial().await {
                Ok(link) => {
                    info!("connected to the guard");
                    self.metrics.guard_connected(true);
                    let mut calls = Calls::new();
                    let ended = self.serve(link, &mut calls, &mut retry).await;
                    calls.detach_all();
                    self.metrics.guard_connected(false);
                    ended
                }
                Err(error) => error,
            };
            warn!(%error, "no connection to the guard");
            retry.wait().await;
        }
    }

    async fn serve<S>(&self, mut link: Link<S>, calls: &mut Calls, retry: &mut Retry) -> LinkError
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        loop {
            let result = tokio::select! {
                Some(done) = calls.join_next() => match done {
                    Ok((request_id, response)) => link.send(request_id, response.into()).await,
                    Err(_) => Err(LinkError::Closed),
                },
                message = link.receive() => match message {
                    Ok(message) => {
                        retry.reset();
                        self.accept(&mut link, calls, message.request_id, message.body).await
                    }
                    Err(error) => Err(refuse_version(&mut link, error).await),
                },
            };
            if let Err(error) = result {
                return error;
            }
        }
    }

    async fn accept<S>(
        &self,
        link: &mut Link<S>,
        calls: &mut Calls,
        request_id: u64,
        body: Option<Body>,
    ) -> Result<(), LinkError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        match body {
            Some(Body::Task(_)) if calls.len() >= MAX_CALLS => {
                let mut answer = denied(DenyCode::DENY_CODE_RATE_LIMITED);
                answer.retry_after_s = 1;
                link.send(request_id, respond(answer).into()).await
            }
            Some(Body::Task(call)) => {
                let handler = Arc::clone(&self.handler);
                calls.spawn(async move { (request_id, handler.handle(*call).await) });
                Ok(())
            }
            Some(Body::TaskAccess(access)) => {
                self.handler
                    .set_access(access.client_ids.into_iter().collect());
                Ok(())
            }
            Some(Body::SignalAck(_)) => Err(LinkError::OutOfPlace),
            None => {
                let answer = denied(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED);
                link.send(request_id, respond(answer).into()).await
            }
        }
    }
}

async fn refuse_version<S>(link: &mut Link<S>, error: LinkError) -> LinkError
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    if let LinkError::Version { request_id, .. } = &error {
        let mut answer = denied(DenyCode::DENY_CODE_VERSION_UNSUPPORTED);
        answer.supported = buffa::MessageField::some(ADAPTER_VERSIONS.into());
        if let Err(unsent) = link.send(*request_id, respond(answer).into()).await {
            return unsent;
        }
    }
    error
}

fn denied(code: DenyCode) -> Denied {
    Denied {
        code: code.into(),
        ..Denied::default()
    }
}
