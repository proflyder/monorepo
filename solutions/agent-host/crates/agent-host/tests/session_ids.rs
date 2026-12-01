use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::{Event, InstanceConfig, SessionId, TurnInput};
use serde_json::Value;

const RUN_SESSION: &str = "watch-tracks-refresh-run-0";

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

fn config() -> Arc<InstanceConfig> {
    let text = "
instance: ids
state_dir: state
persona_file: persona.md
channels:
  app: {}
runner:
  kind: fake
";
    Arc::new(InstanceConfig::parse(text, &instance_dir()).expect("config"))
}

fn host(store_path: &Path, runner: &Arc<FakeRunner>) -> Host {
    let store = Arc::new(Store::open(store_path).expect("store"));
    let runner: Arc<dyn agent_host::Runner> = Arc::clone(runner) as _;
    Host::new(config(), runner, store)
}

async fn run_once(host: &Host, session: &str) -> (SessionId, Event) {
    let _created = host.store.create(session, "watch", None);
    let mut events = host
        .turn(
            session,
            "app",
            TurnInput::text("check"),
            &Value::from("check"),
        )
        .await
        .expect("turn starts");
    let id = host.runner_session(session).expect("runner id");
    let mut last = None;
    while let Some(event) = events.recv().await {
        last = Some(event);
    }
    let _removed = host.store.delete(session);
    (id, last.expect("terminal event"))
}

fn completed(event: &Event) -> bool {
    matches!(event, Event::Completed { .. })
}

#[tokio::test]
async fn two_runs_of_the_same_run_name_get_different_ids() {
    let dir = tempfile::tempdir().unwrap();
    let runner = FakeRunner::new();
    let host = host(&dir.path().join("store.db"), &runner);
    let (first, first_event) = run_once(&host, RUN_SESSION).await;
    let (second, second_event) = run_once(&host, RUN_SESSION).await;
    assert!(completed(&first_event) && completed(&second_event));
    assert_ne!(first, second);
}

#[tokio::test]
async fn a_run_after_a_restart_with_the_same_state_gets_a_new_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let before = {
        let runner = FakeRunner::new();
        run_once(&host(&path, &runner), RUN_SESSION).await.0
    };
    let runner = FakeRunner::new();
    let (after, event) = run_once(&host(&path, &runner), RUN_SESSION).await;
    assert!(completed(&event));
    assert_ne!(before, after);
}

#[tokio::test]
async fn a_run_after_a_failed_run_gets_a_new_id() {
    let dir = tempfile::tempdir().unwrap();
    let runner = FakeRunner::new();
    runner.script(FakeReply::FailBeforeInit("agent process ended".into()));
    let host = host(&dir.path().join("store.db"), &runner);
    let _created = host.store.create(RUN_SESSION, "watch", None);
    let mut events = host
        .turn(
            RUN_SESSION,
            "app",
            TurnInput::text("check"),
            &Value::from("check"),
        )
        .await
        .expect("turn starts");
    let failed_id = host.runner_session(RUN_SESSION).expect("runner id");
    while events.recv().await.is_some() {}
    let mut events = host
        .turn(
            RUN_SESSION,
            "app",
            TurnInput::text("check"),
            &Value::from("check"),
        )
        .await
        .expect("turn starts");
    let retried = host.runner_session(RUN_SESSION).expect("runner id");
    let mut last = None;
    while let Some(event) = events.recv().await {
        last = Some(event);
    }
    assert!(completed(&last.expect("terminal")));
    assert_ne!(failed_id, retried);
}

#[tokio::test]
async fn an_established_conversation_continues_through_resume_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let first = {
        let runner = FakeRunner::new();
        let host = host(&path, &runner);
        host.store.create("chat", "app", None).expect("create");
        let mut events = host
            .turn("chat", "app", TurnInput::text("hi"), &Value::from("hi"))
            .await
            .expect("turn");
        while events.recv().await.is_some() {}
        host.runner_session("chat").expect("id")
    };
    let runner = FakeRunner::new();
    let host = host(&path, &runner);
    let mut events = host
        .turn(
            "chat",
            "app",
            TurnInput::text("again"),
            &Value::from("again"),
        )
        .await
        .expect("turn");
    let mut last = None;
    while let Some(event) = events.recv().await {
        last = Some(event);
    }
    assert_eq!(host.runner_session("chat"), Some(first));
    assert!(matches!(last, Some(Event::Completed { text, .. }) if text.starts_with("resumed")));
}

async fn start_turn(host: &Host, session: &str, text: &str) -> tokio::sync::mpsc::Receiver<Event> {
    host.turn(session, "app", TurnInput::text(text), &Value::from(text))
        .await
        .expect("turn starts")
}

async fn terminal(mut events: tokio::sync::mpsc::Receiver<Event>) -> Event {
    let mut last = None;
    while let Some(event) = events.recv().await {
        last = Some(event);
    }
    last.expect("terminal event")
}

#[tokio::test]
async fn a_second_turn_on_a_shared_session_waits_for_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let runner = FakeRunner::new();
    let host = Arc::new(host(&dir.path().join("store.db"), &runner));
    let _created = host.store.create("tracks", "app", None);
    runner.script(FakeReply::Hang);
    let first = start_turn(&host, "tracks", "scheduled").await;
    let queued = {
        let host = Arc::clone(&host);
        tokio::spawn(async move { terminal(start_turn(&host, "tracks", "manual").await).await })
    };
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(!queued.is_finished());
    assert_eq!(runner.prompts().len(), 1);
    assert!(host.cancel("tracks").await);
    assert!(matches!(
        terminal(first).await,
        Event::Failed {
            kind: agent_host::FailureKind::Cancelled,
            ..
        }
    ));
    let second = queued.await.expect("queued turn");
    assert!(matches!(&second, Event::Completed { text, .. } if text == "resumed: manual"));
}

#[tokio::test]
async fn a_turn_that_cannot_wait_reports_busy_instead_of_starting() {
    let dir = tempfile::tempdir().unwrap();
    let runner = FakeRunner::new();
    let host = host(&dir.path().join("store.db"), &runner);
    let _created = host.store.create("tracks", "app", None);
    runner.script(FakeReply::Hang);
    let _first = start_turn(&host, "tracks", "scheduled").await;
    let second = host
        .turn_within(
            "tracks",
            "app",
            TurnInput::text("manual"),
            &Value::from("manual"),
            std::time::Duration::ZERO,
        )
        .await;
    assert!(matches!(second, Err(agent_host::host::HostError::Busy(_))));
    assert_eq!(runner.prompts().len(), 1);
}
