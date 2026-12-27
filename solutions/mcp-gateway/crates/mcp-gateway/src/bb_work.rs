use std::sync::Arc;

use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkFuture,
    WorkList, WorkResult, WorkState, WorkStatus,
};
use serde::Serialize;
use serde_json::Value;

use crate::bb::{
    BbApi, Error, PROFILE_PERSONAL, SendRequest, SpawnRequest, StatusQuery, TurnResultRequest,
    personal_projects, speech_for_error,
};

const STATUS_LIMIT: usize = 100;

pub struct BbWork {
    api: Arc<dyn BbApi>,
}

impl BbWork {
    #[must_use]
    pub fn new(api: Arc<dyn BbApi>) -> Self {
        Self { api }
    }
}

impl From<Error> for WorkError {
    fn from(error: Error) -> Self {
        let speech = speech_for_error(&error).to_owned();
        Self::new(error.code, speech)
    }
}

impl From<StartWork> for SpawnRequest {
    fn from(work: StartWork) -> Self {
        Self {
            profile: PROFILE_PERSONAL.to_owned(),
            project_id: work.target.unwrap_or_default(),
            provider_id: work.agent.provider.unwrap_or_default(),
            model: work.agent.model.unwrap_or_default(),
            reasoning_level: work.agent.effort.unwrap_or_default(),
            title: work.title.unwrap_or_default(),
            prompt: work.text,
            idempotency_key: work.idempotency_key,
        }
    }
}

fn detail(answer: &impl Serialize) -> Value {
    serde_json::to_value(answer).unwrap_or_default()
}

impl AgentWork for BbWork {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        Box::pin(async move {
            let targets = self.api.targets().await?;
            Ok(personal_projects(&targets)
                .map(|project| Target {
                    id: project.project_id.clone(),
                    name: project.name.clone(),
                    ..Target::default()
                })
                .collect())
        })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(async move {
            let started = self.api.spawn(request.into()).await?;
            Ok(Started {
                detail: detail(&started),
                id: started.thread_id,
                repeated: started.idempotent,
            })
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move {
            let listed = self.api.status(StatusQuery::personal(STATUS_LIMIT)).await?;
            let thread = listed
                .threads
                .iter()
                .find(|thread| thread.id == id && thread.profile == PROFILE_PERSONAL)
                .ok_or_else(Error::thread_not_found)?;
            Ok(WorkStatus {
                state: WorkState::from_bb(&thread.status),
                detail: detail(thread),
            })
        })
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move {
            let request = TurnResultRequest {
                thread_id: id.to_owned(),
                after_seq: after,
            };
            let turn = self.api.turn_result(request).await?;
            Ok(WorkResult {
                state: WorkState::from_bb(&turn.status),
                cursor: turn.completed_seq,
                detail: detail(&turn),
                spoken: turn.spoken,
                text: turn.text,
            })
        })
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async move {
            let request = SendRequest {
                thread_id: request.id,
                text: request.text,
                idempotency_key: request.idempotency_key,
            };
            let sent = self.api.send(request).await?;
            Ok(Sent {
                cursor: sent.after_seq,
                detail: detail(&sent),
            })
        })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move { Ok(self.api.stop(id).await?) })
    }
}

impl WorkList for BbWork {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value> {
        Box::pin(async move {
            let limit = usize::try_from(query.limit).unwrap_or(STATUS_LIMIT);
            let mut asked = StatusQuery::personal(limit);
            asked.recent_hours = query.recent_hours;
            let mut listed = self.api.status(asked).await?;
            listed
                .threads
                .retain(|thread| thread.profile == PROFILE_PERSONAL);
            Ok(detail(&listed))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use agent_work::AgentChoice;
    use serde_json::json;

    use super::*;
    use crate::bb::{BbFuture, Dispatcher, Runner};
    use crate::ssh::Answer;

    #[derive(Default)]
    struct Plugin {
        requests: Mutex<Vec<Value>>,
    }

    impl Runner for Plugin {
        fn run<'a>(&'a self, payload: &'a [u8]) -> BbFuture<'a, Result<Answer, crate::ssh::Error>> {
            let request: Value = serde_json::from_slice(payload).expect("request");
            let result = match request["method"].as_str() {
                Some("targets") => json!({ "projects": [
                    { "projectId": "p1", "name": "Lab", "profile": "personal" },
                    { "projectId": "p2", "name": "Office", "profile": "work" },
                ] }),
                Some("status") => json!({ "threads": [
                    { "id": "t1", "profile": "personal", "status": "waiting_input" },
                    { "id": "t2", "profile": "work", "status": "running" },
                ] }),
                Some("turn_result") => json!({ "status": "idle", "completedSeq": 8, "text": null }),
                _ => json!({ "threadId": "t1", "afterSeq": 5, "idempotent": true }),
            };
            self.requests.lock().expect("requests").push(request);
            let stdout = json!({ "ok": true, "result": result }).to_string().into();
            Box::pin(async move {
                Ok(Answer {
                    stdout,
                    exit_code: Some(0),
                })
            })
        }
    }

    #[tokio::test]
    async fn every_call_is_the_known_request_to_the_plugin() {
        let plugin = Arc::new(Plugin::default());
        let runner: Arc<dyn Runner> = plugin.clone();
        let api = Dispatcher::new(runner, Duration::from_secs(1));
        let work = BbWork::new(Arc::new(api));
        let started = work
            .start(StartWork {
                target: Some("p1".to_owned()),
                agent: AgentChoice {
                    provider: Some("codex".to_owned()),
                    model: Some("m".to_owned()),
                    effort: Some("low".to_owned()),
                    machine: None,
                },
                title: Some("Lab: fix".to_owned()),
                text: "fix".to_owned(),
                idempotency_key: "k1".to_owned(),
            })
            .await
            .expect("start");
        assert_eq!((started.id.as_str(), started.repeated), ("t1", true));
        let sent = work
            .send(SendWork {
                id: "t1".to_owned(),
                text: "go".to_owned(),
                idempotency_key: "k2".to_owned(),
            })
            .await
            .expect("send");
        assert_eq!(sent.cursor, 5);
        let result = work.result("t1", 5).await.expect("result");
        assert_eq!(
            (result.state, result.cursor),
            (WorkState::Finished, Some(8))
        );
        work.stop("t1").await.expect("stop");
        assert_eq!(
            *plugin.requests.lock().expect("requests"),
            [
                json!({ "method": "spawn", "params": {
                    "profile": "personal", "projectId": "p1", "providerId": "codex", "model": "m",
                    "reasoningLevel": "low", "title": "Lab: fix", "prompt": "fix", "idempotencyKey": "k1",
                } }),
                json!({ "method": "send", "params": {
                    "threadId": "t1", "text": "go", "idempotencyKey": "k2",
                } }),
                json!({ "method": "turn_result", "params": { "threadId": "t1", "afterSeq": 5 } }),
                json!({ "method": "stop", "params": { "threadId": "t1" } }),
            ]
        );
    }

    #[tokio::test]
    async fn work_projects_and_threads_stay_hidden() {
        let api = Dispatcher::new(Arc::new(Plugin::default()), Duration::from_secs(1));
        let work = BbWork::new(Arc::new(api));
        let targets = work.targets().await.expect("targets");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].id, "p1");
        let status = work.status("t1").await.expect("status");
        assert_eq!(status.state, WorkState::WaitsForOwner);
        let hidden = work.status("t2").await.expect_err("hidden");
        assert_eq!(hidden.code, "thread_not_found");
    }
}
