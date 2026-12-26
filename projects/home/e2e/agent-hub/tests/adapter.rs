use std::os::unix::fs::MetadataExt as _;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::assistant::TestAdapter;
use agent_hub_e2e::client::{Channel, Device, TASKS, assistant, denial, is_cut, open_app, phone};
use agent_hub_e2e::node::{NodeClock, NodeSetup, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{CANARY, CLOSING_LIMIT, PATIENCE, contains, eventually, logs};
use hub_guard::control::Command;
use hub_protocol::channel::__buffa::oneof::{task_request, task_response};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    DenyCode, GetTaskResult, GetTaskStatus, ListTargets, SendToTask, StartTask, StopTask,
    TaskRequest,
};
use t3_adapter::guard::GuardSocket;
use tokio::net::{TcpStream, UnixStream};

const FIRST: u8 = 4;
const SECOND: u8 = 5;
const TOOLS: [&str; 5] = [
    "t3_thread_interrupt",
    "t3_thread_launch",
    "t3_thread_list",
    "t3_thread_read",
    "t3_thread_send",
];

type Assistant = Channel<TcpStream>;

async fn node_on(relay: &RelayProcess, adapter_user_offset: u32) -> TestNode {
    let setup = NodeSetup {
        relay: relay.into(),
        token: relay.token().await,
        clock: NodeClock::manual(),
        adapter_user_offset,
    };
    let node = TestNode::start(setup, RecordingApp::start(Manner::Echo).await).await;
    node.until_online().await;
    node
}

async fn assistants(node: &TestNode) -> [Assistant; 2] {
    let mut owner = node.enrol(&phone()).await;
    let channels = [
        node.enrol(&assistant(FIRST)).await,
        node.enrol(&assistant(SECOND)).await,
    ];
    for seed in [FIRST, SECOND] {
        owner
            .approve(&phone(), assistant(seed).lasting(TASKS))
            .await;
    }
    channels
}

fn user_of(node: &TestNode) -> u32 {
    std::fs::metadata(node.folder()).expect("metadata").uid()
}

async fn adapter_of(node: &TestNode) -> TestAdapter {
    let clients: [(&Device, &[&str]); 2] = [
        (&assistant(FIRST), &["home"]),
        (&assistant(SECOND), &["home", "lab"]),
    ];
    TestAdapter::start(node.folder(), user_of(node), &clients).await
}

async fn ask(by: &mut Assistant, request: impl Into<task_request::Request>) -> Response {
    by.ask(TaskRequest {
        request: Some(request.into()),
        ..TaskRequest::default()
    })
    .await
}

fn refusal(response: &Response) -> DenyCode {
    let Response::Task(task) = response else {
        return denial(response);
    };
    match &task.response {
        Some(task_response::Response::Denied(denied)) => denied.code.as_known().expect("a code"),
        response => panic!("not refused: {response:?}"),
    }
}

fn started(response: &Response) -> String {
    let Response::Task(task) = response else {
        panic!("{response:?}");
    };
    match &task.response {
        Some(task_response::Response::Status(status)) => status.task_id.clone(),
        response => panic!("{response:?}"),
    }
}

fn aliases(response: &Response) -> Vec<String> {
    let Response::Task(task) = response else {
        panic!("{response:?}");
    };
    match &task.response {
        Some(task_response::Response::Targets(list)) => list.aliases.clone(),
        response => panic!("{response:?}"),
    }
}

fn start(text: &str) -> StartTask {
    StartTask {
        alias: "home".to_owned(),
        text: text.to_owned(),
        idempotency_key: "key-1".to_owned(),
        ..StartTask::default()
    }
}

fn send(task_id: &str, text: &str) -> SendToTask {
    SendToTask {
        task_id: task_id.to_owned(),
        text: text.to_owned(),
        idempotency_key: "key-2".to_owned(),
        ..SendToTask::default()
    }
}

fn every_access(task_id: &str) -> Vec<task_request::Request> {
    let task_id = task_id.to_owned();
    vec![
        GetTaskStatus {
            task_id: task_id.clone(),
            ..GetTaskStatus::default()
        }
        .into(),
        GetTaskResult {
            task_id: task_id.clone(),
            ..GetTaskResult::default()
        }
        .into(),
        send(&task_id, "hello").into(),
        StopTask {
            task_id,
            ..StopTask::default()
        }
        .into(),
    ]
}

async fn until_ready(by: &mut Assistant, text: &str) -> String {
    let mut task = None;
    eventually("the adapter starts a task", PATIENCE, async || {
        let answer = ask(by, start(text)).await;
        if !is_unavailable(&answer) {
            task = Some(started(&answer));
        }
        task.is_some()
    })
    .await;
    task.expect("a task")
}

fn is_unavailable(response: &Response) -> bool {
    let denied = match response {
        Response::Denied(denied) => denied,
        Response::Task(task) => match &task.response {
            Some(task_response::Response::Denied(denied)) => denied,
            _ => return false,
        },
        _ => return false,
    };
    denied.code == DenyCode::DENY_CODE_APP_UNAVAILABLE
}

#[tokio::test(flavor = "multi_thread")]
async fn an_assistant_reaches_only_its_own_tasks_and_answers_no_question() {
    logs::record();
    let relay = RelayProcess::start().await;
    let node = node_on(&relay, 0).await;
    let [mut first, mut second] = assistants(&node).await;
    let adapter = adapter_of(&node).await;
    let text = std::str::from_utf8(CANARY).expect("text");
    let task = until_ready(&mut first, text).await;
    let other = started(&ask(&mut second, start("another")).await);
    assert_ne!(task, other);

    let foreign = StartTask {
        alias: "lab".to_owned(),
        idempotency_key: "key-3".to_owned(),
        ..start("elsewhere")
    };
    let answer = ask(&mut first, foreign).await;
    assert_eq!(refusal(&answer), DenyCode::DENY_CODE_TARGET_UNKNOWN);
    assert_eq!(
        aliases(&ask(&mut first, ListTargets::default()).await),
        ["home"]
    );
    let both = aliases(&ask(&mut second, ListTargets::default()).await);
    assert_eq!(both, ["home", "lab"]);

    let calls = adapter.tools().len();
    for request in every_access(&task) {
        let answer = ask(&mut second, request).await;
        assert_eq!(refusal(&answer), DenyCode::DENY_CODE_TASK_UNKNOWN);
    }
    for guess in ["thread-0", "", "../thread-0"] {
        for request in every_access(guess) {
            let answer = ask(&mut second, request).await;
            assert!(matches!(answer, Response::Denied(_) | Response::Task(_)));
            refusal(&answer);
        }
    }
    assert_eq!(adapter.tools().len(), calls);

    adapter.let_all_wait_for_the_owner();
    for answer in ["yes", "approve", "1"] {
        let answer = ask(&mut first, send(&task, answer)).await;
        assert_eq!(refusal(&answer), DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER);
    }
    let sent = "t3_thread_send".to_owned();
    assert!(!adapter.tools().contains(&sent));
    for request in every_access(&task) {
        ask(&mut first, request).await;
    }
    let tools = adapter.tools();
    assert!(tools.iter().all(|tool| TOOLS.contains(&tool.as_str())));
    assert_eq!(adapter.calls_with(text), 1);

    adapter.stop().await;
    let kept = [node.audit().into_bytes(), adapter.state(), logs::recorded()].concat();
    assert!(contains(&kept, b"AUDIT_ACTION_TASK"));
    for secret in [CANARY, b"PAIRING"] {
        assert!(!contains(&kept, secret));
    }
    let code = first.refused(open_app(TASKS)).await;
    assert_ne!(code, DenyCode::DENY_CODE_UNSPECIFIED);
    node.app.assert_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_node_stops_the_tasks_of_its_assistants() {
    let relay = RelayProcess::start().await;
    let node = node_on(&relay, 0).await;
    let [mut first, mut second] = assistants(&node).await;
    let adapter = adapter_of(&node).await;
    until_ready(&mut first, "one").await;
    started(&ask(&mut second, start("two")).await);
    node.command(Command::Lock).await;
    eventually("both tasks stop", PATIENCE, async || adapter.stops() == 2).await;
    let answer = ask(&mut first, start("again")).await;
    assert_eq!(refusal(&answer), DenyCode::DENY_CODE_LOCKED);
    adapter.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_of_another_account_gets_no_app_socket() {
    let relay = RelayProcess::start().await;
    let own = node_on(&relay, 0).await;
    let foreign = node_on(&relay, 1).await;
    let [mut first, _second] = assistants(&foreign).await;
    for socket in ["tasks.tasks.sock", "tasks.signals.sock"] {
        let stream = UnixStream::connect(foreign.folder().join(socket)).await;
        assert!(is_cut(&mut stream.expect("socket")).await, "{socket}");
    }
    let answer = ask(&mut first, ListTargets::default()).await;
    assert_eq!(refusal(&answer), DenyCode::DENY_CODE_APP_UNAVAILABLE);

    let socket = own.folder().join("tasks.tasks.sock");
    let user = user_of(&own);
    let impostor = GuardSocket::new(socket.clone(), user + 1).dial().await;
    assert!(impostor.is_err());
    let own_guard = GuardSocket::new(socket, user);
    eventually("the guard is recognised", PATIENCE, async || {
        own_guard.dial().await.is_ok()
    })
    .await;
}

async fn close_first(node: &TestNode) {
    let command = Command::CloseGrant {
        client: assistant(FIRST).id().to_string(),
        app: TASKS.to_owned(),
    };
    node.command(command).await;
}

async fn restart(node: &mut TestNode, crash: bool) {
    if crash {
        node.crash().await;
    } else {
        node.stop().await;
    }
    node.run().await.expect("the guard starts again");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_access_of_an_assistant_outlives_the_guard_until_it_is_revoked() {
    for crash in [false, true] {
        let relay = RelayProcess::start().await;
        let mut node = node_on(&relay, 0).await;
        let [mut first, mut second] = assistants(&node).await;
        let adapter = adapter_of(&node).await;
        let task = until_ready(&mut first, "one").await;
        started(&ask(&mut second, start("two")).await);

        restart(&mut node, crash).await;
        assert_eq!(node.open_grants().await, 2);
        eventually("the assistant is back", PATIENCE, async || {
            let Some(mut channel) = node.try_dial(&assistant(FIRST)).await else {
                return false;
            };
            let answer = ask(&mut channel, send(&task, "go on")).await;
            let is_back = !is_unavailable(&answer);
            if is_back {
                assert_eq!(started(&answer), task);
            }
            is_back
        })
        .await;
        assert_eq!(adapter.stops(), 0);

        relay.freeze();
        close_first(&node).await;
        eventually("its task stops", CLOSING_LIMIT, async || {
            adapter.stops() == 1
        })
        .await;
        relay.thaw();
        restart(&mut node, crash).await;
        assert_eq!(node.open_grants().await, 1);

        node.command(Command::Lock).await;
        eventually("the other task stops", CLOSING_LIMIT, async || {
            adapter.stops() == 2
        })
        .await;
        restart(&mut node, crash).await;
        node.command(Command::Unlock).await;
        assert_eq!(node.open_grants().await, 0);
        adapter.stop().await;
    }
}
