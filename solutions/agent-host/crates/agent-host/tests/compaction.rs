use std::path::PathBuf;
use std::sync::Arc;

use agent_host::compaction::Compactor;
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::store::{self, Store};
use agent_host::{Event, InstanceConfig, TurnInput, Usage};
use serde_json::Value;

const IDLE_S: f64 = 900.0;

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

fn host(runner: &Arc<FakeRunner>) -> Arc<Host> {
    let text = "
instance: compaction
state_dir: state
persona_file: persona.md
channels:
  app: {}
runner:
  kind: fake
compaction:
  interval: 15m
  idle: 15m
  threshold: 0.30
  context_window: 1000
";
    let config = Arc::new(InstanceConfig::parse(text, &instance_dir()).expect("config"));
    let store = Arc::new(Store::in_memory().expect("store"));
    let runner: Arc<dyn agent_host::Runner> = Arc::clone(runner) as _;
    Arc::new(Host::new(config, runner, store))
}

fn reply_using(input_tokens: u64) -> FakeReply {
    FakeReply::Events(vec![Event::Completed {
        text: "done".into(),
        usage: Some(Usage {
            input_tokens,
            ..Usage::default()
        }),
    }])
}

async fn chat(host: &Host, runner: &FakeRunner, session: &str, input_tokens: u64) {
    host.store.create(session, "app", None).expect("create");
    runner.script(reply_using(input_tokens));
    let mut events = host
        .turn(session, "app", TurnInput::text("hi"), &Value::from("hi"))
        .await
        .expect("turn");
    while events.recv().await.is_some() {}
}

fn idle_now() -> f64 {
    store::now() + IDLE_S + 1.0
}

#[tokio::test]
async fn idle_session_above_threshold_is_compacted_once() {
    let runner = FakeRunner::new();
    let host = host(&runner);
    chat(&host, &runner, "big", 500).await;
    let compactor = Compactor::new(Arc::clone(&host));
    assert_eq!(compactor.sweep(idle_now()).await, 1);
    assert_eq!(compactor.sweep(idle_now()).await, 0);
    assert_eq!(runner.compacted().len(), 1);
    assert_eq!(host.store.messages("big").unwrap().len(), 2);
    let status = compactor.status();
    assert_eq!(status["compacted"], 1);
    assert!(status["last_compaction"].is_number());
}

#[tokio::test]
async fn below_threshold_or_recent_sessions_are_left_alone() {
    let runner = FakeRunner::new();
    let host = host(&runner);
    chat(&host, &runner, "small", 200).await;
    chat(&host, &runner, "recent", 900).await;
    let compactor = Compactor::new(Arc::clone(&host));
    assert_eq!(compactor.sweep(store::now()).await, 0);
    assert!(runner.compacted().is_empty());
    assert_eq!(compactor.sweep(idle_now()).await, 1);
    assert_eq!(
        runner.compacted(),
        vec![host.runner_session("recent").unwrap()]
    );
}

#[tokio::test]
async fn a_turn_in_flight_blocks_compaction() {
    let runner = FakeRunner::new();
    let host = host(&runner);
    chat(&host, &runner, "busy", 900).await;
    runner.script(FakeReply::Hang);
    let events = host
        .turn("busy", "app", TurnInput::text("more"), &Value::from("more"))
        .await
        .expect("turn");
    let compactor = Compactor::new(Arc::clone(&host));
    assert_eq!(compactor.sweep(idle_now()).await, 0);
    assert!(runner.compacted().is_empty());
    assert!(host.cancel("busy").await);
    drop(events);
}
