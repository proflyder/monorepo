use std::sync::{Arc, Mutex};

use agent_host::bb_tools::{BbTools, Bridge};
use agent_host::config::BbDefaults;
use agent_host::runner::BoxFuture;
use agent_host::work_tools;
use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkFuture,
    WorkList, WorkResult, WorkState, WorkStatus,
};
use serde_json::{Value, json};

#[derive(Default)]
struct RecordingBridge {
    requests: Mutex<Vec<Value>>,
}

fn answer(method: &str) -> Value {
    match method {
        "targets" => json!({ "projects": [{
            "projectId": "proj_1",
            "name": "Lab",
            "profile": "personal",
            "providers": [{ "providerId": "claude-code", "models": [{
                "model": "model-x",
                "defaultReasoningLevel": "high",
                "reasoningLevels": ["low", "high"],
            }] }],
        }] }),
        "status" => json!({ "threads": [
            { "threadId": "thr_1", "status": "idle", "extra": null },
        ] }),
        other => json!({ "threadId": "thr_1", "method": other, "extra": [1, null] }),
    }
}

impl Bridge for RecordingBridge {
    fn call(&self, mut request: Value) -> BoxFuture<'_, Result<Value, String>> {
        let method = request["method"].as_str().unwrap_or_default().to_owned();
        if let Some(key) = request["params"].get_mut("idempotencyKey") {
            assert_eq!(key.as_str().map(str::len), Some(36));
            *key = json!("<key>");
        }
        self.requests.lock().expect("requests").push(request);
        Box::pin(async move { Ok(json!({ "ok": true, "result": answer(&method) })) })
    }
}

async fn call(name: &str, args: Value) -> (Result<Value, String>, Vec<Value>) {
    let bridge = Arc::new(RecordingBridge::default());
    let tools = BbTools::new(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults {
            reasoning_level: Some("low".into()),
            ..BbDefaults::default()
        },
        "token".into(),
    );
    let result = tools.call_tool(name, &args).await;
    let requests = std::mem::take(&mut *bridge.requests.lock().expect("requests"));
    (result, requests)
}

#[tokio::test]
async fn bb_gets_the_same_requests_and_its_answers_pass_unchanged() {
    let thread = json!({ "threadId": "thr_1" });
    let status = json!({ "method": "status", "params": { "limit": 100 } });
    let cases = [
        (
            "bb_thread_start",
            json!({ "project": " lab ", "prompt": " fix it\nnow ", "machine": "node", "model": 5 }),
            vec![
                json!({ "method": "targets", "params": {} }),
                json!({ "method": "spawn", "params": {
                    "profile": "personal",
                    "projectId": "proj_1",
                    "providerId": "claude-code",
                    "model": "model-x",
                    "reasoningLevel": "low",
                    "title": "fix it",
                    "prompt": "fix it\nnow",
                    "idempotencyKey": "<key>",
                    "machine": "node",
                } }),
            ],
            answer("spawn"),
        ),
        (
            "bb_thread_status",
            json!({ "thread_id": "thr_1" }),
            vec![status],
            answer("status")["threads"][0].clone(),
        ),
        (
            "bb_thread_send",
            json!({ "thread_id": "thr_1", "text": " go on " }),
            vec![json!({ "method": "send", "params": {
                "threadId": "thr_1", "text": "go on", "idempotencyKey": "<key>",
            } })],
            answer("send"),
        ),
        (
            "bb_thread_result",
            json!({ "thread_id": "thr_1", "after_seq": 9 }),
            vec![
                json!({ "method": "turn_result", "params": { "threadId": "thr_1", "afterSeq": 9 } }),
            ],
            answer("turn_result"),
        ),
        (
            "bb_thread_stop",
            json!({ "thread_id": "thr_1" }),
            vec![json!({ "method": "stop", "params": thread })],
            answer("stop"),
        ),
        (
            "bb_threads",
            json!({ "recent_hours": 24 }),
            vec![json!({ "method": "status", "params": { "limit": 20, "recentHours": 24 } })],
            answer("status"),
        ),
    ];
    for (name, args, requests, result) in cases {
        assert_eq!(call(name, args).await, (Ok(result), requests), "{name}");
    }
}

#[tokio::test]
async fn refusals_keep_their_words_and_reach_nobody() {
    let long = "x".repeat(bb_targets::MAX_PROMPT_BYTES + 1);
    for (name, args, words) in [
        (
            "bb_thread_start",
            json!({ "project": "lab" }),
            "prompt is required",
        ),
        (
            "bb_thread_start",
            json!({ "project": "lab", "prompt": long }),
            "prompt is too long",
        ),
        (
            "bb_thread_start",
            json!({ "prompt": "x" }),
            "project is required: no default project is configured",
        ),
        ("bb_thread_status", json!({}), "thread_id is required"),
        (
            "bb_thread_send",
            json!({ "text": "x" }),
            "thread_id is required",
        ),
        (
            "bb_thread_send",
            json!({ "thread_id": "thr_1", "text": " " }),
            "text is required",
        ),
        (
            "bb_thread_send",
            json!({ "thread_id": "thr_1", "text": long }),
            "text is too long",
        ),
        (
            "bb_thread_result",
            json!({ "thread_id": 7 }),
            "thread_id is required",
        ),
        ("bb_thread_stop", json!({}), "thread_id is required"),
        (
            "bb_thread_approve",
            json!({ "thread_id": "thr_1" }),
            "unknown tool bb_thread_approve",
        ),
        (
            "bb_thread_answer",
            json!({ "thread_id": "thr_1" }),
            "unknown tool bb_thread_answer",
        ),
    ] {
        assert_eq!(
            call(name, args).await,
            (Err(words.to_owned()), Vec::new()),
            "{name}"
        );
    }
    let (missing, _) = call("bb_thread_status", json!({ "thread_id": "thr_2" })).await;
    assert_eq!(
        missing,
        Err("thread thr_2 is not visible to this instance".to_owned())
    );
}

#[derive(Default)]
struct FakeWork {
    calls: Mutex<Vec<String>>,
}

impl FakeWork {
    fn note<T: Send + 'static>(&self, call: String, answer: T) -> WorkFuture<'_, T> {
        self.calls.lock().expect("calls").push(call);
        Box::pin(async move { Ok(answer) })
    }
}

impl AgentWork for FakeWork {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        let lab = Target {
            id: "lab".to_owned(),
            name: "lab".to_owned(),
        };
        self.note("targets".to_owned(), vec![lab])
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        let call = format!("start {:?} {}", request.target, request.text);
        let started = Started {
            id: "task".to_owned(),
            repeated: false,
            detail: json!("started"),
        };
        self.note(call, started)
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        let status = WorkStatus {
            state: WorkState::Running,
            detail: json!("status"),
        };
        self.note(format!("status {id}"), status)
    }

    fn result<'a>(&'a self, id: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        let result = WorkResult {
            state: WorkState::Finished,
            cursor: None,
            spoken: None,
            text: String::new(),
            detail: json!("result"),
        };
        self.note(format!("result {id} {after}"), result)
    }

    fn send(&self, request: SendWork) -> WorkFuture<'_, Sent> {
        let sent = Sent {
            cursor: 0,
            detail: json!("sent"),
        };
        self.note(format!("send {} {}", request.id, request.text), sent)
    }

    fn stop<'a>(&'a self, _: &'a str) -> WorkFuture<'a, Value> {
        self.calls.lock().expect("calls").push("stop".to_owned());
        Box::pin(async { Err(WorkError::new("code", "not yours")) })
    }
}

impl WorkList for FakeWork {
    fn list(&self, query: ListWork) -> WorkFuture<'_, Value> {
        let call = format!("list {} {:?}", query.limit, query.recent_hours);
        self.note(call, json!("list"))
    }
}

#[tokio::test]
async fn the_tools_work_with_any_implementation_and_offer_no_approval() {
    let work = FakeWork::default();
    let args = json!({ "project": "lab", "prompt": "fix", "thread_id": "task", "text": "yes" });
    let mut answers = Vec::new();
    for name in [
        "bb_thread_start",
        "bb_thread_status",
        "bb_thread_send",
        "bb_thread_result",
        "bb_thread_stop",
        "bb_thread_approve",
        "bb_thread_answer",
    ] {
        answers.push(work_tools::call(&work, name, &args).await);
    }
    assert_eq!(
        answers,
        [
            Ok(json!("started")),
            Ok(json!("status")),
            Ok(json!("sent")),
            Ok(json!("result")),
            Err("not yours".to_owned()),
            Err("unknown tool bb_thread_approve".to_owned()),
            Err("unknown tool bb_thread_answer".to_owned()),
        ]
    );
    assert_eq!(
        *work.calls.lock().expect("calls"),
        [
            "start Some(\"lab\") fix",
            "status task",
            "send task yes",
            "result task 0",
            "stop"
        ]
    );
}

#[tokio::test]
async fn bb_fills_the_typed_answers() {
    let tools = BbTools::new(
        Arc::new(RecordingBridge::default()),
        BbDefaults::default(),
        "token".into(),
    );
    let work: &dyn AgentWork = &*tools;
    let targets = work.targets().await.expect("targets");
    assert_eq!(
        (targets[0].id.as_str(), targets[0].name.as_str()),
        ("proj_1", "Lab")
    );
    let status = work.status("thr_1").await.expect("status");
    assert_eq!(status.state, WorkState::Finished);
    let request = StartWork {
        target: Some("lab".to_owned()),
        text: "fix".to_owned(),
        idempotency_key: "k".repeat(36),
        ..StartWork::default()
    };
    assert_eq!(work.start(request).await.expect("start").id, "thr_1");
}

#[tokio::test]
async fn a_chosen_hub_gets_the_tool_calls_and_bb_gets_none() {
    let bridge = Arc::new(RecordingBridge::default());
    let work = Arc::new(FakeWork::default());
    let tools = BbTools::new(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults::default(),
        "token".into(),
    )
    .with_hub(work.clone());
    let started = tools
        .call_tool(
            "bb_thread_start",
            &json!({ "project": "Lab", "prompt": "fix" }),
        )
        .await;
    assert_eq!(started, Ok(json!("started")));
    for (name, args) in [
        ("bb_thread_start", json!({ "prompt": "fix" })),
        (
            "bb_thread_start",
            json!({ "project": "garden", "prompt": "fix" }),
        ),
        ("bb_thread_approve", json!({ "thread_id": "task" })),
    ] {
        assert!(tools.call_tool(name, &args).await.is_err(), "{name}");
    }
    for args in [json!({}), json!({ "limit": 1000, "recent_hours": 24 })] {
        let listed = tools.call_tool("bb_threads", &args).await;
        assert_eq!(listed, Ok(json!("list")));
    }
    assert_eq!(
        *work.calls.lock().expect("calls"),
        [
            "targets",
            "start Some(\"lab\") fix",
            "targets",
            "list 20 None",
            "list 100 Some(24)"
        ]
    );
    assert!(bridge.requests.lock().expect("requests").is_empty());
}
