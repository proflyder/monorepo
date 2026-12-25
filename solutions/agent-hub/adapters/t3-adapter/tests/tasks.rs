mod support;

use hub_protocol::channel::__buffa::oneof::task_response::Response;
use hub_protocol::channel::{
    DenyCode, GetTaskResult, GetTaskStatus, ListTargets, SendToTask, StartTask, StopTask, TaskState,
};
use hub_protocol::contract::MAX_TASK_RESULT_CHARS;
use support::guard::{GuardSide, response};
use support::{Bench, CANARY};
use t3_adapter::app;
use t3_adapter::tasks::AllowList;

const CLIENT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const LIST: &[u8] = br#"{"targets":{"home":{"project":"p-1","provider":"claude","model":"m",
    "effort":{"option":"effort","value":"low"},"mode":"auto-accept-edits"}}}"#;

async fn started(bench: &Bench) -> GuardSide {
    let allowed = AllowList::parse(LIST).expect("list");
    app::tasks(&bench.supervisor, &bench.common(), bench.pairing(), allowed)
        .await
        .expect("start");
    let guard = bench.guard.accept().await;
    while bench.t3.world().tokens.is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    guard
}

fn state(response: &Response) -> TaskState {
    let Response::Status(status) = response else {
        panic!("not a status: {response:?}");
    };
    status.state.as_known().expect("state")
}

fn code(response: &Response) -> Option<DenyCode> {
    let Response::Denied(denied) = response else {
        panic!("not a denial: {response:?}");
    };
    denied.code.as_known()
}

#[tokio::test]
async fn a_task_goes_from_start_to_stop_and_leaves_no_text_behind() {
    let bench = Bench::new().await;
    let mut guard = started(&bench).await;
    guard.access(&[CLIENT]).await;
    let targets = guard.ask(CLIENT, ListTargets::default()).await;
    assert!(matches!(targets, Response::Targets(list) if list.aliases == ["home"]));
    let start = StartTask {
        alias: "home".to_owned(),
        text: format!("{CANARY} prompt"),
        idempotency_key: "k-1".to_owned(),
        ..StartTask::default()
    };
    let first = guard.ask(CLIENT, start.clone()).await;
    let Response::Status(task) = &first else {
        panic!("not started: {first:?}");
    };
    let id = task.task_id.clone();
    assert_eq!(guard.ask(CLIENT, start).await, first);
    let launched = bench.t3.world().calls[0].1.clone();
    assert_eq!(launched["runtimeMode"], "auto-accept-edits");
    assert_eq!(launched["modelSelection"]["options"][0]["value"], "low");

    bench.t3.world().threads[0].approval = true;
    let status = GetTaskStatus {
        task_id: id.clone(),
        ..GetTaskStatus::default()
    };
    let waits = guard.ask(CLIENT, status.clone()).await;
    assert_eq!(state(&waits), TaskState::TASK_STATE_NEEDS_APPROVAL);
    let send = SendToTask {
        task_id: id.clone(),
        text: format!("{CANARY} yes"),
        idempotency_key: "k-2".to_owned(),
        ..SendToTask::default()
    };
    let refused = guard.ask(CLIENT, send.clone()).await;
    assert_eq!(
        code(&refused),
        Some(DenyCode::DENY_CODE_TASK_WAITS_FOR_OWNER)
    );

    let long = "\u{1f600}".repeat(MAX_TASK_RESULT_CHARS + 1);
    {
        let mut world = bench.t3.world();
        world.threads[0].approval = false;
        world.threads[0].status = "completed";
        world.threads[0].answer = long;
    }
    let result = GetTaskResult {
        task_id: id.clone(),
        ..GetTaskResult::default()
    };
    let Response::Result(result) = guard.ask(CLIENT, result).await else {
        panic!("no result");
    };
    assert_eq!(result.text.chars().count(), MAX_TASK_RESULT_CHARS);
    assert!(result.truncated);

    let sent = guard.ask(CLIENT, send).await;
    assert_eq!(state(&sent), TaskState::TASK_STATE_RUNNING);
    let stop = StopTask {
        task_id: id,
        ..StopTask::default()
    };
    let stopped = guard.ask(CLIENT, stop).await;
    assert_eq!(state(&stopped), TaskState::TASK_STATE_STOPPED);
    bench.stop().await;
    assert_eq!(bench.t3.world().accesses, ["auto-accept-edits"]);
    let mut tools = bench.t3.tools();
    tools.sort_unstable();
    tools.dedup();
    assert_eq!(
        tools,
        [
            "t3_thread_interrupt",
            "t3_thread_launch",
            "t3_thread_read",
            "t3_thread_send"
        ]
    );
    bench.assert_nowhere(&[CANARY, "secret-token", "PAIRING"]);
}

#[tokio::test]
async fn a_guard_without_a_common_version_is_told_so_and_left() {
    let bench = Bench::new().await;
    let mut guard = started(&bench).await;
    guard.versions = Some((7, 9));
    guard.send(3, None).await;
    let message = guard.receive().await;
    assert_eq!(message.request_id, 3);
    let answer = response(message);
    assert_eq!(code(&answer), Some(DenyCode::DENY_CODE_VERSION_UNSUPPORTED));
    let Response::Denied(denied) = answer else {
        unreachable!()
    };
    assert_eq!(denied.supported.as_option().map(|range| range.max), Some(2));
    let mut next = bench.guard.accept().await;
    let targets = next.ask(CLIENT, ListTargets::default()).await;
    assert!(matches!(targets, Response::Targets(_)));
    bench.stop().await;
}

#[tokio::test]
async fn an_unknown_request_is_refused_and_the_link_stays() {
    let bench = Bench::new().await;
    let mut guard = started(&bench).await;
    guard.send(4, None).await;
    let answer = response(guard.receive().await);
    assert_eq!(code(&answer), Some(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED));
    let targets = guard.ask(CLIENT, ListTargets::default()).await;
    assert!(matches!(targets, Response::Targets(_)));
    bench.stop().await;
}

#[tokio::test]
async fn a_task_stops_when_the_adapter_learns_that_the_access_ended() {
    let bench = Bench::new().await;
    let mut guard = started(&bench).await;
    let start = StartTask {
        alias: "home".to_owned(),
        text: "prompt".to_owned(),
        idempotency_key: "k-1".to_owned(),
        ..StartTask::default()
    };
    guard.access(&[CLIENT]).await;
    let begun = guard.ask(CLIENT, start).await;
    let Response::Status(task) = &begun else {
        panic!("not started: {begun:?}");
    };
    drop(guard);
    let mut next = bench.guard.accept().await;
    next.access(&[]).await;
    let status = GetTaskStatus {
        task_id: task.task_id.clone(),
        ..GetTaskStatus::default()
    };
    let stopped = tokio::time::timeout(support::PATIENCE, async {
        while state(&next.ask(CLIENT, status.clone()).await) != TaskState::TASK_STATE_STOPPED {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    });
    stopped.await.expect("stopped in time");
    assert!(
        bench
            .t3
            .tools()
            .iter()
            .any(|tool| tool == "t3_thread_interrupt")
    );
    bench.stop().await;
}
