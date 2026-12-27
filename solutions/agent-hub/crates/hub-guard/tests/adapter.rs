mod support;

use std::time::Duration;

use hub_guard::control::Command;
use hub_guard::platform::connect;
use hub_protocol::adapter::guard_to_adapter::Body as FromGuard;
use hub_protocol::adapter::{AdapterSignal, AdapterToGuard, GuardToAdapter, TaskCall};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::task_response::Response as TaskReply;
use hub_protocol::channel::{
    AgentChoice, Denied, DenyCode, ListTargets, ListTasks, StartTask, Target, TargetList, TaskList,
    TaskRequest, TaskResponse, TaskResult, TaskStatus,
};
use hub_protocol::common::{SignalKind, VersionRange};
use hub_protocol::contract::{
    ADAPTER_VERSIONS, MAX_AGENT_FIELD_CHARS, MAX_LIST_ENTRIES, MAX_TASK_RESULT_CHARS,
    MAX_TASK_TITLE_CHARS,
};
use hub_protocol::frame;
use hub_transport::ByteStream;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::time::timeout;

use support::*;

const NODES_AT_ONCE: u8 = 40;
const RETURNS: u8 = 200;

struct TestAdapter(Box<dyn ByteStream>);

impl TestAdapter {
    async fn signals(node: &TestNode) -> Self {
        Self::connect(node, "tasks.signals.sock").await
    }

    async fn tasks(node: &TestNode) -> Self {
        Self::tasks_with_access(node).await.0
    }

    async fn tasks_with_access(node: &TestNode) -> (Self, Vec<String>) {
        let mut adapter = Self::connect(node, "tasks.tasks.sock").await;
        let clients = adapter.access().await;
        let second = Self::connect(node, "tasks.tasks.sock").await;
        second.expect_refusal().await;
        (adapter, clients)
    }

    async fn access(&mut self) -> Vec<String> {
        let frame = timeout(PATIENCE, self.receive())
            .await
            .expect("access in time")
            .expect("frame");
        match frame.body {
            Some(FromGuard::TaskAccess(access)) => access.client_ids,
            body => panic!("{body:?}"),
        }
    }

    async fn expect_refusal(mut self) {
        let answer = timeout(PATIENCE, self.receive()).await;
        assert!(answer.expect("closed in time").is_none());
    }

    async fn connect(node: &TestNode, socket: &str) -> Self {
        let socket = node.directory.path().join(socket);
        Self(connect(&socket).await.expect("adapter socket"))
    }

    async fn send(&mut self, request_id: u64, frame: AdapterToGuard) {
        let frame = AdapterToGuard {
            versions: VersionRange::from(ADAPTER_VERSIONS).into(),
            request_id,
            ..frame
        };
        let bytes = frame::encode(&frame).expect("frame");
        self.0.write_all(&bytes).await.expect("write");
    }

    async fn signal(&mut self, signal: AdapterSignal) {
        let frame = AdapterToGuard {
            body: signal.into(),
            ..AdapterToGuard::default()
        };
        self.send(0, frame).await;
    }

    async fn receive(&mut self) -> Option<GuardToAdapter> {
        let mut prefix = [0; 4];
        self.0.read_exact(&mut prefix).await.ok()?;
        let length = usize::try_from(u32::from_be_bytes(prefix)).expect("length");
        let mut body = vec![0; length];
        self.0.read_exact(&mut body).await.ok()?;
        Some(frame::decode_body(&body).expect("message"))
    }

    async fn call(&mut self) -> (u64, TaskCall) {
        let frame = timeout(PATIENCE, self.receive())
            .await
            .expect("a call in time")
            .expect("frame");
        match frame.body {
            Some(FromGuard::Task(call)) => (frame.request_id, *call),
            body => panic!("{body:?}"),
        }
    }

    async fn answer(&mut self, response: Option<TaskReply>) {
        let (id, _) = self.call().await;
        let response = TaskResponse {
            response,
            ..TaskResponse::default()
        };
        let frame = AdapterToGuard {
            body: response.into(),
            ..AdapterToGuard::default()
        };
        self.send(id, frame).await;
    }
}

fn signal(id: u8) -> AdapterSignal {
    AdapterSignal {
        signal_id: vec![id; hub_protocol::contract::SIGNAL_ID_BYTES],
        kind: SignalKind::SIGNAL_KIND_FINISHED.into(),
        r#ref: vec![1; hub_protocol::contract::SIGNAL_REF_BYTES],
        occurred_at_unix_ms: 5,
        ..AdapterSignal::default()
    }
}

fn targets() -> TaskRequest {
    TaskRequest {
        request: ListTargets::default().into(),
        ..TaskRequest::default()
    }
}

fn start(text: &str) -> TaskRequest {
    TaskRequest {
        request: StartTask {
            alias: "lab".to_owned(),
            text: text.to_owned(),
            idempotency_key: "key".to_owned(),
            ..StartTask::default()
        }
        .into(),
        ..TaskRequest::default()
    }
}

fn refusal(code: DenyCode) -> Option<TaskReply> {
    Denied {
        code: code.into(),
        ..Denied::default()
    }
    .into()
}

async fn with_task_grant() -> (TestNode, TestChannel) {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let tasks = node.enrol(&assistant()).await;
    owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    (node, tasks)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_is_confirmed_only_after_the_relay_has_it() {
    let mut node = TestNode::start().await;
    let mut adapter = TestAdapter::signals(&node).await;
    let short = AdapterSignal {
        signal_id: vec![1],
        ..signal(1)
    };
    adapter.signal(short).await;
    adapter.signal(signal(2)).await;
    let acknowledged = adapter.receive().await.expect("frame");
    let Some(FromGuard::SignalAck(ack)) = acknowledged.body else {
        panic!("no confirmation");
    };
    assert_eq!(ack.signal_id, signal(2).signal_id);
    let delivered = node.relay.next_signal().await.expect("signal");
    assert_eq!(delivered.signal_id, signal(2).signal_id);
    assert_eq!(delivered.node_id, node_id(&node).to_string());

    node.cut_relay();
    adapter.signal(signal(3)).await;
    let waiting = timeout(Duration::from_millis(500), adapter.receive()).await;
    assert!(waiting.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_needs_a_version_the_right_mode_and_the_right_account() {
    let node = TestNode::start().await;
    for name in ["tasks.signals.sock", "tasks.tasks.sock"] {
        #[cfg(unix)]
        assert_eq!(mode_of(&node.directory.path().join(name)), 0o660, "{name}");
        let mut silent = TestAdapter::connect(&node, name).await;
        let frame = AdapterToGuard {
            request_id: 1,
            ..AdapterToGuard::default()
        };
        let bytes = frame::encode(&frame).expect("frame");
        if name == "tasks.tasks.sock" {
            silent.access().await;
        }
        silent.0.write_all(&bytes).await.expect("write");
        silent.expect_refusal().await;
    }

    let mut signals = TestAdapter::signals(&node).await;
    let response = AdapterToGuard {
        body: TaskResponse::default().into(),
        ..AdapterToGuard::default()
    };
    signals.send(1, response).await;
    signals.expect_refusal().await;
    let mut tasks = TestAdapter::tasks(&node).await;
    tasks.signal(signal(1)).await;
    tasks.expect_refusal().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_of_another_account_is_refused() {
    let node = TestNode::start().await;
    let (own, foreign) = (node.account, another_account(node.account));
    node.config
        .change(&format!("uid: {own}"), &format!("uid: {foreign}"));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    TestAdapter::signals(&node).await.expect_refusal().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_adapter_connection_lives_per_socket() {
    let (node, mut tasks) = with_task_grant().await;
    let mut first = TestAdapter::tasks(&node).await;
    tasks.send(targets()).await;
    first.answer(TargetList::default().into()).await;
    assert!(matches!(tasks.receive().await, Response::Task(_)));
    drop(first);
    let mut signals = TestAdapter::signals(&node).await;
    signals.signal(signal(1)).await;
    signals.receive().await.expect("confirmation");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_leaves_with_its_app() {
    let node = TestNode::start().await;
    drop(TestAdapter::signals(&node).await);
    node.config.change("[signals, tasks]", "[tasks]");
    let socket = node.directory.path().join("tasks.signals.sock");
    for _ in 0..500 {
        if !socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!socket.exists());
    assert!(node.directory.path().join("tasks.tasks.sock").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_reaches_the_adapter_with_the_client_and_leaves_no_text_in_the_log() {
    let (node, mut tasks) = with_task_grant().await;
    let mut adapter = TestAdapter::tasks(&node).await;
    tasks.send(start("water the plants")).await;
    let (id, call) = adapter.call().await;
    assert_eq!(call.client_id, assistant().id().to_string());
    assert_eq!(call.request.as_option(), Some(&start("water the plants")));
    let frame = AdapterToGuard {
        body: TaskResponse {
            response: refusal(DenyCode::DENY_CODE_TASK_UNKNOWN),
            ..TaskResponse::default()
        }
        .into(),
        ..AdapterToGuard::default()
    };
    adapter.send(id + 100, frame.clone()).await;
    adapter.send(id, frame).await;
    assert!(matches!(tasks.receive().await, Response::Task(_)));
    let log = node.log();
    assert!(log.contains("AUDIT_ACTION_TASK") && !log.contains("plants"));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_task_refusals_of_the_adapter_pass() {
    let (node, mut tasks) = with_task_grant().await;
    let mut adapter = TestAdapter::tasks(&node).await;
    for (from_adapter, seen) in [
        (
            DenyCode::DENY_CODE_TARGET_UNKNOWN,
            DenyCode::DENY_CODE_TARGET_UNKNOWN,
        ),
        (
            DenyCode::DENY_CODE_TASK_UNKNOWN,
            DenyCode::DENY_CODE_TASK_UNKNOWN,
        ),
        (
            DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER,
            DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER,
        ),
        (
            DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT,
            DenyCode::DENY_CODE_IDEMPOTENCY_CONFLICT,
        ),
        (
            DenyCode::DENY_CODE_AGENT_NOT_ALLOWED,
            DenyCode::DENY_CODE_AGENT_NOT_ALLOWED,
        ),
        (DenyCode::DENY_CODE_LOCKED, DenyCode::DENY_CODE_INTERNAL),
        (DenyCode::DENY_CODE_NO_GRANT, DenyCode::DENY_CODE_INTERNAL),
    ] {
        tasks.send(start("text")).await;
        adapter.answer(refusal(from_adapter)).await;
        let Response::Task(answer) = tasks.receive().await else {
            panic!("no task answer");
        };
        let Some(TaskReply::Denied(refused)) = answer.response else {
            panic!("not refused");
        };
        assert_eq!(refused.code, seen);
    }
    let long = TaskResult {
        text: "x".repeat(MAX_TASK_RESULT_CHARS + 1),
        ..TaskResult::default()
    };
    let many = TaskList {
        tasks: vec![TaskStatus::default(); MAX_LIST_ENTRIES + 1],
        ..TaskList::default()
    };
    let targets_without_end = TargetList {
        targets: vec![Target::default(); MAX_LIST_ENTRIES + 1],
        ..TargetList::default()
    };
    for response in [None, long.into(), many.into(), targets_without_end.into()] {
        tasks.send(targets()).await;
        adapter.answer(response).await;
        assert_eq!(denied(&tasks.receive().await), DenyCode::DENY_CODE_INTERNAL);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_list_is_asked_for_one_client_and_is_not_an_event() {
    let (node, mut tasks) = with_task_grant().await;
    let mut adapter = TestAdapter::tasks(&node).await;
    let request = TaskRequest {
        request: ListTasks::default().into(),
        ..TaskRequest::default()
    };
    let before = node.log();
    tasks.send(request.clone()).await;
    let (id, call) = adapter.call().await;
    assert_eq!(call.client_id, assistant().id().to_string());
    assert_eq!(call.request.as_option(), Some(&request));
    let listed = TaskResponse {
        response: TaskList {
            tasks: vec![TaskStatus {
                task_id: "task-1".to_owned(),
                turn: 2,
                ..TaskStatus::default()
            }],
            ..TaskList::default()
        }
        .into(),
        ..TaskResponse::default()
    };
    let frame = AdapterToGuard {
        body: listed.clone().into(),
        ..AdapterToGuard::default()
    };
    adapter.send(id, frame).await;
    let Response::Task(answer) = tasks.receive().await else {
        panic!("no task answer");
    };
    assert_eq!(*answer, listed);
    assert_eq!(node.log(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_needs_a_role_a_grant_a_form_and_an_adapter() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut tasks = node.enrol(&assistant()).await;
    assert_eq!(
        owner.refused(targets()).await,
        DenyCode::DENY_CODE_ROLE_FORBIDDEN
    );
    assert_eq!(tasks.refused(targets()).await, DenyCode::DENY_CODE_NO_GRANT);
    owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    assert_eq!(
        tasks.refused(targets()).await,
        DenyCode::DENY_CODE_APP_UNAVAILABLE
    );
    assert_eq!(
        tasks.refused(start("")).await,
        DenyCode::DENY_CODE_PROTOCOL_VIOLATION
    );
    let title = "t".repeat(MAX_TASK_TITLE_CHARS + 1);
    let model = "m".repeat(MAX_AGENT_FIELD_CHARS + 1);
    for (title, model) in [(title, String::new()), (String::new(), model)] {
        let named = StartTask {
            alias: "lab".to_owned(),
            text: "text".to_owned(),
            idempotency_key: "key".to_owned(),
            title,
            agent: buffa::MessageField::some(AgentChoice {
                model,
                ..AgentChoice::default()
            }),
            ..StartTask::default()
        };
        let request = TaskRequest {
            request: named.into(),
            ..TaskRequest::default()
        };
        assert_eq!(
            tasks.refused(request).await,
            DenyCode::DENY_CODE_PROTOCOL_VIOLATION
        );
    }
    assert_eq!(
        tasks.refused(TaskRequest::default()).await,
        DenyCode::DENY_CODE_REQUEST_UNSUPPORTED
    );
    let mut adapter = TestAdapter::tasks(&node).await;
    tasks.send(targets()).await;
    adapter.call().await;
    drop(adapter);
    assert_eq!(
        denied(&tasks.receive().await),
        DenyCode::DENY_CODE_APP_UNAVAILABLE
    );
    node.break_log();
    assert_eq!(
        tasks.refused(start("text")).await,
        DenyCode::DENY_CODE_AUDIT_UNAVAILABLE
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_adapter_learns_every_end_of_access() {
    let client = assistant().id().to_string();
    let mut endings = tokio::task::JoinSet::new();
    for ending in ["close", "revoke", "approver", "lock", "damage"] {
        let client = client.clone();
        endings.spawn(async move {
            let (node, _tasks) = with_task_grant().await;
            let (mut adapter, clients) = TestAdapter::tasks_with_access(&node).await;
            assert_eq!(clients, std::slice::from_ref(&client), "{ending}");
            match ending {
                "close" => {
                    let app = TASKS.to_owned();
                    node.command(Command::CloseGrant { client, app }).await;
                }
                "revoke" => {
                    node.command(Command::Revoke { client }).await;
                }
                "approver" => {
                    let client = phone().id().to_string();
                    node.command(Command::Revoke { client }).await;
                }
                "lock" => {
                    node.command(Command::Lock).await;
                }
                _ => node.config.set("node_name: ["),
            }
            assert!(adapter.access().await.is_empty(), "{ending}");
        });
    }
    while let Some(ended) = endings.join_next().await {
        ended.expect("ended");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_that_returns_at_once_is_not_a_second_one() {
    let node = TestNode::start().await;
    for _ in 0..RETURNS {
        let mut adapter = TestAdapter::connect(&node, "tasks.tasks.sock").await;
        adapter.access().await;
        adapter.signal(signal(1)).await;
        adapter.expect_refusal().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_learns_the_end_of_access_before_its_socket_goes() {
    let mut nodes = tokio::task::JoinSet::new();
    for number in 0..NODES_AT_ONCE {
        nodes.spawn(async move {
            let (node, _tasks) = with_task_grant().await;
            let (mut adapter, clients) = TestAdapter::tasks_with_access(&node).await;
            assert_eq!(clients.len(), 1);
            if number % 2 == 0 {
                node.config.set("node_name: [");
            } else {
                node.config
                    .change("modes: [signals, tasks]", "modes: [signals]");
            }
            assert!(adapter.access().await.is_empty(), "node {number}");
            adapter.expect_refusal().await;
        });
    }
    while let Some(told) = nodes.join_next().await {
        told.expect("told");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_that_was_away_learns_the_state_first() {
    let (node, mut tasks) = with_task_grant().await;
    drop(TestAdapter::tasks(&node).await);
    node.command(Command::Lock).await;
    let (mut adapter, clients) = TestAdapter::tasks_with_access(&node).await;
    assert!(clients.is_empty());

    node.command(Command::Unlock).await;
    let mut owner = node.connect(phone().seed, 9).await;
    owner
        .approve(&phone(), assistant().open_until_revoked())
        .await;
    tasks.send(targets()).await;
    assert_eq!(adapter.access().await, [assistant().id().to_string()]);
    adapter.call().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_adapter_hears_of_no_end_when_the_guard_restarts() {
    let (node, _tasks) = with_task_grant().await;
    let (adapter, _) = TestAdapter::tasks_with_access(&node).await;
    let node = node.restart().await.expect("restarted");
    adapter.expect_refusal().await;
    let (_adapter, clients) = TestAdapter::tasks_with_access(&node).await;
    assert_eq!(clients, [assistant().id().to_string()]);
}
