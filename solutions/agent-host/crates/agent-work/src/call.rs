use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ListWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkList, WorkResult,
    WorkStatus,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkCall {
    Targets {},
    Start { work: StartWork },
    Status { id: String },
    Result { id: String, after: i64 },
    Send { message: SendWork },
    Stop { id: String },
    List { query: ListWork },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkAnswer {
    Targets(Vec<Target>),
    Started(Started),
    Status(WorkStatus),
    Result(WorkResult),
    Sent(Sent),
    Stopped(Value),
    List(Value),
    Refused(WorkError),
}

pub async fn perform(work: &dyn WorkList, call: WorkCall) -> WorkAnswer {
    let answer = match call {
        WorkCall::Targets {} => work.targets().await.map(WorkAnswer::Targets),
        WorkCall::Start { work: start } => work.start(start).await.map(WorkAnswer::Started),
        WorkCall::Status { id } => work.status(&id).await.map(WorkAnswer::Status),
        WorkCall::Result { id, after } => work.result(&id, after).await.map(WorkAnswer::Result),
        WorkCall::Send { message } => work.send(message).await.map(WorkAnswer::Sent),
        WorkCall::Stop { id } => work.stop(&id).await.map(WorkAnswer::Stopped),
        WorkCall::List { query } => work.list(query).await.map(WorkAnswer::List),
    };
    answer.unwrap_or_else(WorkAnswer::Refused)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::WorkState;

    #[test]
    fn calls_and_answers_survive_the_way_as_json() {
        let call = WorkCall::Start {
            work: StartWork {
                target: Some("lab".to_owned()),
                text: "fix".to_owned(),
                idempotency_key: "k1".to_owned(),
                ..StartWork::default()
            },
        };
        let text = serde_json::to_string(&call).expect("call");
        assert_eq!(serde_json::from_str::<WorkCall>(&text).expect("back"), call);
        let answer = WorkAnswer::Result(WorkResult {
            state: WorkState::WaitsForOwner,
            cursor: Some(3),
            spoken: None,
            text: "done".to_owned(),
            detail: json!({ "status": "waiting_input" }),
        });
        let text = serde_json::to_string(&answer).expect("answer");
        assert_eq!(
            serde_json::from_str::<WorkAnswer>(&text).expect("back"),
            answer
        );
    }

    #[test]
    fn a_call_that_answers_a_question_or_an_approval_does_not_exist() {
        for name in ["approve", "answer", "grant", "respond"] {
            let call = json!({ "call": name, "id": "task-1" });
            assert!(serde_json::from_value::<WorkCall>(call).is_err(), "{name}");
        }
        let extra = json!({ "call": "stop", "id": "task-1", "access": "full" });
        assert!(serde_json::from_value::<WorkCall>(extra).is_err());
    }
}
