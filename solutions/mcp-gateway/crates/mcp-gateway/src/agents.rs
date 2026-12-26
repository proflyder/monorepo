use std::time::Duration;

use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkAnswer, WorkCall,
    WorkError, WorkFuture, WorkList, WorkResult, WorkStatus,
};
use serde_json::Value;

use crate::assistants::Upstream;
use crate::bb::{PROFILE_PERSONAL, SPEECH_UNAVAILABLE, StatusResult, Thread};

pub const CALL_PATH: &str = "/api/agents/call";
const CALL_TIMEOUT: Duration = Duration::from_secs(75);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const ACTIVE: [&str; 3] = ["starting", "running", "waiting_input"];

pub struct AssistantWork {
    http: reqwest::Client,
    url: String,
    token: String,
}

impl AssistantWork {
    pub fn new(upstream: &Upstream) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(CALL_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| format!("assistant agents client: {error}"))?;
        Ok(Self {
            http,
            url: format!("{}{CALL_PATH}", upstream.url.trim_end_matches('/')),
            token: upstream.token.clone(),
        })
    }

    async fn call(&self, call: WorkCall) -> Result<WorkAnswer, WorkError> {
        let failed = |kind: &str| {
            tracing::warn!(kind, "assistant agents call failed");
            WorkError::new("assistant_unavailable", SPEECH_UNAVAILABLE)
        };
        let body = serde_json::to_vec(&call).map_err(|_| failed("encode"))?;
        let response = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| failed("request"))?;
        if !response.status().is_success() {
            return Err(failed("status"));
        }
        let answer = response.bytes().await.map_err(|_| failed("body"))?;
        match serde_json::from_slice(&answer).map_err(|_| failed("decode"))? {
            WorkAnswer::Refused(error) => Err(error),
            answer => Ok(answer),
        }
    }
}

fn unexpected() -> WorkError {
    WorkError::new("protocol", SPEECH_UNAVAILABLE)
}

impl AgentWork for AssistantWork {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        Box::pin(async move {
            match self.call(WorkCall::Targets {}).await? {
                WorkAnswer::Targets(targets) => Ok(targets),
                _ => Err(unexpected()),
            }
        })
    }

    fn start(&self, work: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(async move {
            match self.call(WorkCall::Start { work }).await? {
                WorkAnswer::Started(started) => Ok(started),
                _ => Err(unexpected()),
            }
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move {
            match self.call(WorkCall::Status { id: id.to_owned() }).await? {
                WorkAnswer::Status(status) => Ok(status),
                _ => Err(unexpected()),
            }
        })
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move {
            let id = id.to_owned();
            match self.call(WorkCall::Result { id, after }).await? {
                WorkAnswer::Result(result) => Ok(result),
                _ => Err(unexpected()),
            }
        })
    }

    fn send(&self, message: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move {
            match self.call(WorkCall::Send { message }).await? {
                WorkAnswer::Sent(sent) => Ok(sent),
                _ => Err(unexpected()),
            }
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move {
            match self.call(WorkCall::Stop { id: id.to_owned() }).await? {
                WorkAnswer::Stopped(detail) => Ok(detail),
                _ => Err(unexpected()),
            }
        })
    }
}

impl WorkList for AssistantWork {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value> {
        Box::pin(async move {
            match self.call(WorkCall::List { query }).await? {
                WorkAnswer::List(listed) => Ok(listed),
                _ => Err(unexpected()),
            }
        })
    }
}

pub async fn threads(work: &dyn WorkList, query: ListWork) -> Result<Vec<Thread>, WorkError> {
    let listed = work.list(query).await?;
    let listed: StatusResult = serde_json::from_value(listed).map_err(|_| unexpected())?;
    let threads = listed.threads.into_iter().map(|mut thread| {
        if thread.profile.is_empty() {
            PROFILE_PERSONAL.clone_into(&mut thread.profile);
        }
        if thread.title.is_empty() {
            thread.title.clone_from(&thread.project);
        }
        thread
    });
    Ok(threads
        .filter(|thread| thread.profile == PROFILE_PERSONAL)
        .collect())
}

#[must_use]
pub fn is_active(thread: &Thread) -> bool {
    ACTIVE.contains(&thread.status.as_str())
}
