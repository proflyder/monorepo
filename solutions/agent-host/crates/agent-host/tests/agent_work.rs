use std::sync::{Arc, Mutex};

use agent_host::agents::{Agents, HUB_NOT_READY, tool_list};
use agent_host::config::AgentsConfig;
use agent_host::store::Store;
use agent_host::work_tools;
use agent_work::{
    AgentChoice, AgentOption, AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target,
    WorkError, WorkFuture, WorkList, WorkResult, WorkState, WorkStatus,
};
use agent_work_hub::Failure;
use serde_json::{Value, json};

fn settings(target: Option<&str>, locked: bool) -> AgentsConfig {
    AgentsConfig {
        listen: "127.0.0.1:0".to_owned(),
        hub_state_dir: "hub".into(),
        relay: None,
        target: target.map(str::to_owned),
        locked,
        names_file: None,
        prompt_rules: None,
        monitor_interval_s: 60,
    }
}

fn agents(work: &Arc<FakeWork>, target: Option<&str>, locked: bool) -> Agents {
    let hub = Arc::clone(work) as Arc<dyn WorkList>;
    Agents::new(Some(hub), &settings(target, locked), "token".into())
}

#[tokio::test]
async fn refusals_keep_their_words_and_reach_nobody() {
    let long = "x".repeat(agent_names::MAX_PROMPT_BYTES + 1);
    for (name, args, words) in [
        (
            "agent_thread_start",
            json!({ "project": "lab" }),
            "prompt is required",
        ),
        (
            "agent_thread_start",
            json!({ "prompt": "x" }),
            "project is required",
        ),
        ("agent_thread_status", json!({}), "thread_id is required"),
        (
            "agent_thread_send",
            json!({ "text": "x" }),
            "thread_id is required",
        ),
        (
            "agent_thread_send",
            json!({ "thread_id": "task", "text": " " }),
            "text is required",
        ),
        (
            "agent_thread_result",
            json!({ "thread_id": 7 }),
            "thread_id is required",
        ),
        ("agent_thread_stop", json!({}), "thread_id is required"),
        (
            "agent_thread_approve",
            json!({ "thread_id": "task" }),
            "unknown tool agent_thread_approve",
        ),
    ] {
        let work = Arc::new(FakeWork::default());
        let answer = agents(&work, None, false).call_tool(name, &args).await;
        assert_eq!(answer, Err(words.to_owned()), "{name}");
        assert!(work.calls.lock().expect("calls").is_empty(), "{name}");
    }
    let work = Arc::new(FakeWork::default());
    let order = json!({ "project": "lab", "prompt": long });
    let refused = agents(&work, None, false)
        .call_tool("agent_thread_start", &order)
        .await;
    assert_eq!(refused, Err("prompt is too long".to_owned()));
    assert_eq!(*work.calls.lock().expect("calls"), ["targets"]);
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
async fn the_hub_gets_the_tool_calls() {
    let work = Arc::new(FakeWork::default());
    let tools = agents(&work, None, false);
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
}

#[tokio::test]
async fn the_agent_the_owner_names_is_one_the_node_offers() {
    let start = async |offers: Vec<AgentOption>, model: &str, effort: &str| {
        let work = Arc::new(FakeWork {
            agents: offers,
            ..FakeWork::default()
        });
        let order = json!({
            "project": "lab", "prompt": "fix", "model": model, "reasoning_level": effort,
        });
        let answer = agents(&work, None, false)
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
    let work = Arc::new(FakeWork::default());
    let tools = agents(&work, Some("lab"), true);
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
    let nowhere = agents(&work, None, true);
    let refused = nowhere
        .call_tool("agent_thread_start", &json!({ "prompt": "fix" }))
        .await;
    assert!(refused.expect_err("no target").contains("agents.target"));
}

#[tokio::test]
async fn an_unenrolled_hub_refuses_every_call() {
    let tools = Agents::new(None, &settings(None, false), "token".into());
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
}

#[tokio::test]
async fn the_tasks_of_the_hub_keep_the_titles_they_were_started_with() {
    let work = Arc::new(FakeWork {
        rows: json!({ "threads": [{ "threadId": "task" }, { "threadId": "old" }] }),
        ..FakeWork::default()
    });
    let store = Arc::new(Store::in_memory().expect("store"));
    let tools = agents(&work, None, false).with_titles(store);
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
fn the_start_tool_asks_for_a_confirmation_and_hides_what_is_locked() {
    let start = |locked: bool| {
        let listed = tool_list(locked);
        let tools = listed.as_array().expect("tools");
        let start = tools.iter().find(|t| t["name"] == "agent_thread_start");
        start.expect("start tool").clone()
    };
    for locked in [true, false] {
        let description = start(locked)["description"].to_string();
        assert!(description.contains("only after the owner explicitly confirmed"));
        assert_eq!(description.contains("locked"), locked, "{description}");
        let properties = &start(locked)["inputSchema"]["properties"];
        for key in ["project", "model", "reasoning_level"] {
            assert_eq!(properties.get(key).is_none(), locked, "{key}");
        }
        assert!(properties.get("machine").is_none());
    }
}
