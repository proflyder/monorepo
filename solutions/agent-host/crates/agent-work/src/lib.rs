mod call;

use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use call::{WorkAnswer, WorkCall, perform};

pub type WorkFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, WorkError>> + Send + 'a>>;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("{message}")]
pub struct WorkError {
    pub code: String,
    pub message: String,
}

impl WorkError {
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub agents: Vec<AgentOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOption {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub efforts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentChoice {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub machine: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartWork {
    pub target: Option<String>,
    pub agent: AgentChoice,
    pub title: Option<String>,
    pub text: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendWork {
    pub id: String,
    pub text: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum WorkState {
    Starting,
    Running,
    WaitsForOwner,
    Finished,
    Failed,
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Started {
    pub id: String,
    pub repeated: bool,
    pub detail: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkStatus {
    pub state: WorkState,
    pub detail: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkResult {
    pub state: WorkState,
    pub cursor: Option<i64>,
    pub spoken: Option<String>,
    pub text: String,
    pub detail: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub cursor: i64,
    pub detail: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListWork {
    pub limit: u32,
    pub recent_hours: Option<u32>,
}

pub trait AgentWork: Send + Sync {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>>;

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started>;

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus>;

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult>;

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent>;

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value>;
}

pub trait WorkList: AgentWork {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value>;
}

impl WorkState {
    #[must_use]
    pub fn from_bb(status: &str) -> Self {
        match status {
            "starting" => Self::Starting,
            "running" => Self::Running,
            "waiting_input" => Self::WaitsForOwner,
            "idle" => Self::Finished,
            "failed" => Self::Failed,
            other => Self::Other(other.to_owned()),
        }
    }

    #[must_use]
    pub fn as_bb(&self) -> &str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::WaitsForOwner => "waiting_input",
            Self::Finished => "idle",
            Self::Failed => "failed",
            Self::Other(status) => status,
        }
    }
}

impl From<String> for WorkState {
    fn from(status: String) -> Self {
        Self::from_bb(&status)
    }
}

impl From<WorkState> for String {
    fn from(state: WorkState) -> Self {
        state.as_bb().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bb_status_survives_the_way_through_the_trait() {
        for status in [
            "starting",
            "running",
            "waiting_input",
            "idle",
            "failed",
            "",
            "archived",
        ] {
            assert_eq!(WorkState::from_bb(status).as_bb(), status);
        }
        assert_eq!(WorkState::from_bb("idle"), WorkState::Finished);
    }
}
