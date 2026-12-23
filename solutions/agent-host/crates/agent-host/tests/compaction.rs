use std::path::PathBuf;
use std::sync::Arc;

use agent_host::compaction::{Compactor, ContextUsage, Decision, SessionFiles};
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::store::{self, Store};
use agent_host::{Event, InstanceConfig, SessionHandle, SessionId, TurnInput, Usage};
use serde_json::Value;

const IDLE_S: f64 = 900.0;

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

const STREAM_SESSION: &str = "11111111-1111-4111-8111-111111111111";
const RPC_THREAD: &str = "22222222-2222-4222-8222-222222222222";

fn session_files_dir() -> PathBuf {
    let path = std::env::var("SESSION_FILES_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/session-files"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("session files dir")
}

fn host(runner: &Arc<FakeRunner>) -> Arc<Host> {
    host_with_override(runner, "  context_window: 1000\n")
}

fn host_with_override(runner: &Arc<FakeRunner>, extra: &str) -> Arc<Host> {
    let text = format!(
        "
instance: compaction
state_dir: state
persona_file: persona.md
channels:
  app: {{}}
runner:
  kind: fake
compaction:
  interval: 15m
  idle: 15m
  threshold: 0.30
{extra}"
    );
    let config = Arc::new(InstanceConfig::parse(&text, &instance_dir()).expect("config"));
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

fn remembered(host: &Host, session: &str, native_id: Option<&str>) {
    host.store.create(session, "app", None).expect("create");
    let handle = SessionHandle {
        id: SessionId::fresh(),
        channel: "app".into(),
        established: true,
        native_id: native_id.map(str::to_owned),
        prompt: None,
    };
    host.store.set_handle(session, &handle).expect("handle");
}

#[test]
fn stream_session_file_yields_last_main_assistant_usage() {
    let files = SessionFiles::Stream(session_files_dir().join("stream"));
    assert_eq!(
        files.read(STREAM_SESSION),
        Some(ContextUsage {
            tokens: 80_000,
            window: None,
            model: Some("main-model".into()),
        })
    );
    assert_eq!(files.read("33333333-3333-4333-8333-333333333333"), None);
}

#[test]
fn rpc_rollout_yields_last_token_count_with_window() {
    let files = SessionFiles::Rpc(session_files_dir().join("rpc"));
    assert_eq!(
        files.read(RPC_THREAD),
        Some(ContextUsage {
            tokens: 120_000,
            window: Some(258_000),
            model: Some("rpc-model".into()),
        })
    );
}

#[tokio::test]
async fn sessions_without_turns_since_deploy_are_backfilled_and_compacted() {
    let runner = FakeRunner::new();
    let host = host_with_override(&runner, "");
    remembered(&host, "old", Some(RPC_THREAD));
    remembered(
        &host,
        "missing",
        Some("44444444-4444-4444-8444-444444444444"),
    );
    let files = Some(SessionFiles::Rpc(session_files_dir().join("rpc")));
    let compactor = Compactor::with_files(Arc::clone(&host), files);
    assert_eq!(compactor.backfill(), 1);
    assert_eq!(host.context("old").map(|usage| usage.tokens), Some(120_000));
    let report = compactor.run(idle_now(), true).await;
    let decision = |session: &str| {
        report
            .iter()
            .find(|item| item.session == session)
            .map(|item| item.decision)
    };
    assert_eq!(decision("old"), Some(Decision::WouldCompact));
    assert_eq!(decision("missing"), Some(Decision::NoUsage));
    assert!(runner.compacted().is_empty());
    assert_eq!(compactor.sweep(idle_now()).await, 1);
    assert_eq!(runner.compacted().len(), 1);
    assert_eq!(host.context("old").map(|usage| usage.tokens), Some(0));
}

#[tokio::test]
async fn unknown_window_is_skipped_until_the_runner_reports_one() {
    let runner = FakeRunner::new();
    let host = host_with_override(&runner, "");
    remembered(&host, "quiet", Some(STREAM_SESSION));
    let files = Some(SessionFiles::Stream(session_files_dir().join("stream")));
    let compactor = Compactor::with_files(Arc::clone(&host), files);
    let report = compactor.run(idle_now(), false).await;
    assert_eq!(report[0].decision, Decision::WindowUnknown);
    assert_eq!(report[0].tokens, Some(80_000));
    assert_eq!(report[0].window, None);
    assert!(runner.compacted().is_empty());
    assert_eq!(compactor.status()["window_unknown"], 1);

    host.store.create("live", "app", None).expect("create");
    runner.script(FakeReply::Events(vec![Event::Completed {
        text: "done".into(),
        usage: Some(Usage {
            input_tokens: 10,
            context_window: std::num::NonZeroU64::new(200_000),
            model: Some("main-model".into()),
            ..Usage::default()
        }),
    }]));
    let mut events = host
        .turn("live", "app", TurnInput::text("hi"), &Value::from("hi"))
        .await
        .expect("turn");
    while events.recv().await.is_some() {}
    let report = compactor.run(idle_now(), false).await;
    let quiet = report.iter().find(|item| item.session == "quiet").unwrap();
    assert_eq!(quiet.window, Some(200_000));
    assert_eq!(quiet.decision, Decision::Compacted);
}

#[tokio::test]
async fn detected_window_beats_missing_config() {
    let runner = FakeRunner::new();
    let host = host_with_override(&runner, "");
    host.store.create("big", "app", None).expect("create");
    runner.script(FakeReply::Events(vec![Event::Completed {
        text: "done".into(),
        usage: Some(Usage {
            input_tokens: 400,
            context_window: std::num::NonZeroU64::new(1000),
            ..Usage::default()
        }),
    }]));
    let mut events = host
        .turn("big", "app", TurnInput::text("hi"), &Value::from("hi"))
        .await
        .expect("turn");
    while events.recv().await.is_some() {}
    let compactor = Compactor::with_files(Arc::clone(&host), None);
    let report = compactor.run(idle_now(), true).await;
    assert_eq!(report[0].window, Some(1000));
    assert_eq!(report[0].decision, Decision::WouldCompact);
    assert!(agent_host::compaction::render(&report).contains("would_compact"));
}

const CATALOG_THREAD: &str = "01a28a02-84cb-77c0-8604-42c0c3c91aa2";

fn catalog_files() -> SessionFiles {
    SessionFiles::Rpc(session_files_dir().join("rpc-catalog"))
}

#[test]
fn models_cache_gives_effective_window_per_model() {
    let files = catalog_files();
    assert_eq!(files.model_window("gpt-6.3-astra"), Some(258_400));
    assert_eq!(files.model_window("gpt-6.2-sol"), Some(475_000));
    assert_eq!(files.model_window("codex-auto-review"), Some(272_000));
    assert_eq!(files.model_window("unknown-model"), None);
    assert_eq!(
        SessionFiles::Stream(session_files_dir().join("stream")).model_window("gpt-6.3-astra"),
        None
    );
}

#[test]
fn rollout_without_reported_window_still_yields_tokens_and_model() {
    assert_eq!(
        catalog_files().read(CATALOG_THREAD),
        Some(ContextUsage {
            tokens: 187_397,
            window: None,
            model: Some("gpt-6.3-astra".into()),
        })
    );
}

#[tokio::test]
async fn rollout_without_window_resolves_through_models_cache() {
    let runner = FakeRunner::new();
    let host = host_with_override(&runner, "");
    remembered(&host, "chat_owner", Some(CATALOG_THREAD));
    let compactor = Compactor::with_files(Arc::clone(&host), Some(catalog_files()));
    let report = compactor.run(idle_now(), true).await;
    assert_eq!(report[0].window, Some(258_400));
    assert_eq!(report[0].model.as_deref(), Some("gpt-6.3-astra"));
    assert_eq!(report[0].decision, Decision::WouldCompact);
    assert_eq!(compactor.status()["window_unknown"], 0);
}

#[tokio::test]
async fn live_usage_without_window_or_model_borrows_them_from_the_rollout() {
    let runner = FakeRunner::new();
    let host = host_with_override(&runner, "");
    remembered(&host, "chat_owner", Some(CATALOG_THREAD));
    agent_host::compaction::record_context(
        &host.store,
        "chat_owner",
        &ContextUsage {
            tokens: 100_000,
            window: None,
            model: None,
        },
    )
    .expect("record");
    let compactor = Compactor::with_files(Arc::clone(&host), Some(catalog_files()));
    assert_eq!(compactor.backfill(), 1);
    assert_eq!(compactor.backfill(), 0);
    assert_eq!(
        host.context("chat_owner"),
        Some(ContextUsage {
            tokens: 100_000,
            window: None,
            model: Some("gpt-6.3-astra".into()),
        })
    );
    let report = compactor.run(idle_now(), false).await;
    assert_eq!(report[0].window, Some(258_400));
    assert_eq!(report[0].decision, Decision::Compacted);
    assert_eq!(runner.compacted().len(), 1);
}

#[tokio::test]
async fn a_failed_compaction_is_retried_later_each_time() {
    let runner = FakeRunner::new();
    let host = host(&runner);
    chat(&host, &runner, "big", 500).await;
    let compactor = Compactor::new(Arc::clone(&host));
    runner.refuse_compaction(true);
    let start = idle_now();
    let interval = 900.0;
    let decision = async |now: f64| compactor.run(now, false).await[0].decision;
    assert_eq!(decision(start).await, Decision::Failed);
    assert_eq!(decision(start + interval).await, Decision::Postponed);
    assert_eq!(decision(start + 2.0 * interval).await, Decision::Failed);
    assert_eq!(decision(start + 4.0 * interval).await, Decision::Postponed);
    runner.refuse_compaction(false);
    assert_eq!(decision(start + 6.0 * interval).await, Decision::Compacted);
    chat(&host, &runner, "other", 500).await;
    assert!(host.delete_session("big").expect("deleted"));
    assert_eq!(host.context("big"), None);
    assert!(host.context("other").is_some());
}
