use std::sync::{Arc, Mutex};

use agent_host::agents::{Agents, HUB_NOT_READY, tool_list};
use agent_host::bb_tools::{BbTools, Bridge};
use agent_host::config::{Backend, BbDefaults};
use agent_host::runner::BoxFuture;
use agent_host::store::Store;
use agent_host::work_tools;
use agent_work::{
    AgentChoice, AgentOption, AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target,
    WorkError, WorkFuture, WorkList, WorkResult, WorkState, WorkStatus,
};
use agent_work_hub::Failure;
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
    let threads = BbTools::new(
        Arc::clone(&bridge) as Arc<dyn Bridge>,
        BbDefaults {
            reasoning_level: Some("low".into()),
            ..BbDefaults::default()
        },
    );
    let tools = Agents::new(threads, "token".into());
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
            "agent_thread_start",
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
            "agent_thread_status",
            json!({ "thread_id": "thr_1" }),
            vec![status],
            answer("status")["threads"][0].clone(),
        ),
        (
            "agent_thread_send",
            json!({ "thread_id": "thr_1", "text": " go on " }),
            vec![json!({ "method": "send", "params": {
                "threadId": "thr_1", "text": "go on", "idempotencyKey": "<key>",
            } })],
            answer("send"),
        ),
        (
            "agent_thread_result",
            json!({ "thread_id": "thr_1", "after_seq": 9 }),
            vec![
                json!({ "method": "turn_result", "params": { "threadId": "thr_1", "afterSeq": 9 } }),
            ],
            answer("turn_result"),
        ),
        (
            "agent_thread_stop",
            json!({ "thread_id": "thr_1" }),
            vec![json!({ "method": "stop", "params": thread })],
            answer("stop"),
        ),
        (
            "agent_threads",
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
            "agent_thread_start",
            json!({ "project": "lab" }),
            "prompt is required",
        ),
        (
            "agent_thread_start",
            json!({ "project": "lab", "prompt": long }),
            "prompt is too long",
        ),
        (
            "agent_thread_start",
            json!({ "prompt": "x" }),
            "project is required: no default project is configured",
        ),
        ("agent_thread_status", json!({}), "thread_id is required"),
        (
            "agent_thread_send",
            json!({ "text": "x" }),
            "thread_id is required",
        ),
        (
            "agent_thread_send",
            json!({ "thread_id": "thr_1", "text": " " }),
            "text is required",
        ),
        (
            "agent_thread_send",
            json!({ "thread_id": "thr_1", "text": long }),
            "text is too long",
        ),
        (
            "agent_thread_result",
            json!({ "thread_id": 7 }),
            "thread_id is required",
        ),
        ("agent_thread_stop", json!({}), "thread_id is required"),
        (
            "agent_thread_approve",
            json!({ "thread_id": "thr_1" }),
            "unknown tool agent_thread_approve",
        ),
        (
            "agent_thread_answer",
            json!({ "thread_id": "thr_1" }),
            "unknown tool agent_thread_answer",
        ),
    ] {
        assert_eq!(
            call(name, args).await,
            (Err(words.to_owned()), Vec::new()),
            "{name}"
        );
    }
    let (missing, _) = call("agent_thread_status", json!({ "thread_id": "thr_2" })).await;
    assert_eq!(
        missing,
        Err("thread thr_2 is not visible to this instance".to_owned())
    );
}

#[derive(Default)]
struct FakeWork {
    calls: Mutex<Vec<String>>,
    rows: Value,
    agents: Vec<AgentOption>,
    chosen: Mutex<Vec<AgentChoice>>,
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
            agents: self.agents.clone(),
        };
        self.note("targets".to_owned(), vec![lab])
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        let call = format!("start {:?} {}", request.target, request.text);
        self.chosen.lock().expect("chosen").push(request.agent);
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
        let rows = if self.rows.is_null() {
            json!("list")
        } else {
            self.rows.clone()
        };
        self.note(call, rows)
    }
}

#[tokio::test]
async fn the_tools_work_with_any_implementation_and_offer_no_approval() {
    let work = FakeWork::default();
    let args = json!({ "project": "lab", "prompt": "fix", "thread_id": "task", "text": "yes" });
    let mut answers = Vec::new();
    for name in [
        "agent_thread_start",
        "agent_thread_status",
        "agent_thread_send",
        "agent_thread_result",
        "agent_thread_stop",
        "agent_thread_approve",
        "agent_thread_answer",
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
            Err("unknown tool agent_thread_approve".to_owned()),
            Err("unknown tool agent_thread_answer".to_owned()),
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
    let tools = BbTools::new(Arc::new(RecordingBridge::default()), BbDefaults::default());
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

fn on_hub(
    bridge: &Arc<RecordingBridge>,
    work: Option<Arc<dyn WorkList>>,
    locked: bool,
    target: Option<&str>,
) -> Agents {
    let threads = BbTools::with_lock(
        Arc::clone(bridge) as Arc<dyn Bridge>,
        BbDefaults::default(),
        locked,
    );
    Agents::new(threads, "token".into())
        .with_hub(work, target.map(str::to_owned))
        .starting_in(Backend::Hub)
}

#[tokio::test]
async fn a_chosen_hub_gets_the_tool_calls_and_bb_gets_none() {
    let bridge = Arc::new(RecordingBridge::default());
    let work = Arc::new(FakeWork::default());
    let tools = on_hub(&bridge, Some(work.clone()), false, None);
    let started = tools
        .call_tool(
            "agent_thread_start",
            &json!({ "project": "Lab", "prompt": "fix" }),
        )
        .await;
    assert_eq!(started, Ok(json!("started")));
    for (name, args) in [
        ("agent_thread_start", json!({ "prompt": "fix" })),
        ("agent_thread_start", json!({ "project": "lab" })),
        (
            "agent_thread_start",
            json!({ "project": "garden", "prompt": "fix" }),
        ),
        ("agent_thread_approve", json!({ "thread_id": "task" })),
    ] {
        assert!(tools.call_tool(name, &args).await.is_err(), "{name}");
    }
    for args in [json!({}), json!({ "limit": 1000, "recent_hours": 24 })] {
        let listed = tools.call_tool("agent_threads", &args).await;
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

#[tokio::test]
async fn the_agent_the_owner_names_is_one_the_node_offers() {
    let bridge = Arc::new(RecordingBridge::default());
    let start = async |agents: Vec<AgentOption>, model: &str, effort: &str| {
        let work = Arc::new(FakeWork {
            agents,
            ..FakeWork::default()
        });
        let order = json!({
            "project": "lab", "prompt": "fix", "model": model, "reasoning_level": effort,
        });
        let answer = on_hub(&bridge, Some(work.clone()), false, None)
            .call_tool("agent_thread_start", &order)
            .await;
        let chosen = work.chosen.lock().expect("chosen").pop();
        answer.map(|_| chosen.expect("started"))
    };
    let offered = || {
        vec![AgentOption {
            provider: "runner".to_owned(),
            model: "model-x".to_owned(),
            efforts: vec!["low".to_owned()],
        }]
    };
    let chosen = AgentChoice {
        provider: Some("runner".to_owned()),
        model: Some("model-x".to_owned()),
        effort: Some("low".to_owned()),
        machine: None,
    };
    assert_eq!(start(offered(), "Model X", "low").await, Ok(chosen));
    for (model, effort) in [("model-y", "low"), ("model-x", "high")] {
        let refused = start(offered(), model, effort).await.expect_err("refused");
        assert!(refused.contains("runner model-x (low)"), "{refused}");
    }
    let old_node = start(Vec::new(), "model-x", "low").await;
    assert_eq!(old_node, Err(Failure::AgentChosenByNode.text().to_owned()));
    let default = start(Vec::new(), "", "").await;
    assert_eq!(default, Ok(AgentChoice::default()));
}

#[tokio::test]
async fn a_locked_instance_starts_only_its_own_project_on_the_hub() {
    let bridge = Arc::new(RecordingBridge::default());
    let work = Arc::new(FakeWork::default());
    let tools = on_hub(&bridge, Some(work.clone()), true, Some("lab"));
    for (key, value) in [
        ("project", "other"),
        ("provider", "p"),
        ("model", "m"),
        ("reasoning_level", "low"),
        ("machine", "x"),
    ] {
        let refused = tools
            .call_tool("agent_thread_start", &json!({ "prompt": "x", key: value }))
            .await
            .expect_err(key);
        assert!(refused.contains(&format!("{key} is locked")), "{refused}");
    }
    tools
        .call_tool("agent_thread_start", &json!({ "prompt": "fix" }))
        .await
        .expect("own project");
    assert_eq!(
        *work.calls.lock().expect("calls"),
        ["start Some(\"lab\") fix"]
    );
    let nowhere = on_hub(&bridge, Some(work), true, None);
    let refused = nowhere
        .call_tool("agent_thread_start", &json!({ "prompt": "fix" }))
        .await;
    assert!(refused.expect_err("no target").contains("agents.target"));
}

#[tokio::test]
async fn an_unenrolled_hub_refuses_and_never_falls_back_to_bb() {
    let bridge = Arc::new(RecordingBridge::default());
    let tools = on_hub(&bridge, None, false, None);
    for name in [
        "agent_threads",
        "agent_thread_start",
        "agent_thread_status",
        "agent_thread_send",
        "agent_thread_result",
        "agent_thread_stop",
    ] {
        let args = json!({ "project": "lab", "prompt": "x", "thread_id": "t", "text": "x" });
        let refused = tools.call_tool(name, &args).await;
        assert_eq!(refused, Err(HUB_NOT_READY.to_owned()), "{name}");
    }
    assert!(bridge.requests.lock().expect("requests").is_empty());
}

#[tokio::test]
async fn the_tasks_of_the_hub_keep_the_titles_they_were_started_with() {
    let bridge = Arc::new(RecordingBridge::default());
    let work = Arc::new(FakeWork {
        rows: json!({ "threads": [{ "threadId": "task" }, { "threadId": "old" }] }),
        ..FakeWork::default()
    });
    let store = Arc::new(Store::in_memory().expect("store"));
    let tools = on_hub(&bridge, Some(work), false, None).with_titles(store);
    let order = json!({ "project": "lab", "prompt": "fix", "title": "Fix the alarm" });
    tools
        .call_tool("agent_thread_start", &order)
        .await
        .expect("start");
    assert_eq!(
        tools.call_tool("agent_threads", &json!({})).await,
        Ok(json!({ "threads": [
            { "threadId": "task", "title": "Fix the alarm" },
            { "threadId": "old" },
        ] }))
    );
}

#[test]
fn no_text_of_the_tools_names_the_backend() {
    for backend in [Backend::Bb, Backend::Hub] {
        for locked in [true, false] {
            let listed = tool_list(backend, locked).to_string().to_lowercase();
            assert!(!listed.contains("bb"), "{listed}");
        }
    }
    let hub = tool_list(Backend::Hub, false).to_string();
    assert!(hub.contains("reasoning_level"), "{hub}");
    assert!(!hub.contains("machine id"), "{hub}");
}
