use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_host::connectors::ConnectorHealth;
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::login::{LoginState, LoginStatus};
use agent_host::store::Store;
use agent_host::{Event, FailureKind, InstanceConfig, TurnInput};
use serde_json::Value;

const SLACK: &str = "mcp__claude_ai_Slack__*";

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

fn host(runner: &Arc<FakeRunner>, required: &[&str]) -> Arc<Host> {
    let text = "
instance: connectors
state_dir: state
persona_file: persona.md
channels:
  app: {}
  watch: {}
runner:
  kind: fake
";
    let config = Arc::new(InstanceConfig::parse(text, &instance_dir()).expect("config"));
    let store = Arc::new(Store::in_memory().expect("store"));
    let fake: Arc<dyn agent_host::Runner> = Arc::clone(runner) as _;
    let mut host = Host::new(config, fake, store);
    let mut map = BTreeMap::new();
    map.insert(
        "watch".to_owned(),
        required
            .iter()
            .map(|pattern| (*pattern).to_owned())
            .collect(),
    );
    host.connectors = Arc::new(ConnectorHealth::new(map, Duration::from_secs(600)));
    Arc::new(host)
}

fn reply(tools: &[&str], text: &str) -> FakeReply {
    FakeReply::Events(vec![
        Event::ToolsReported {
            tools: tools.iter().map(|tool| (*tool).to_owned()).collect(),
        },
        Event::Completed {
            text: text.into(),
            usage: None,
        },
    ])
}

async fn run(host: &Host, session: &str, channel: &str) -> Event {
    host.store.create(session, channel, None).expect("create");
    let mut events = host
        .turn(session, channel, TurnInput::text("check"), &Value::Null)
        .await
        .expect("turn");
    while let Some(event) = events.recv().await {
        if event.is_terminal() {
            return event;
        }
    }
    panic!("no terminal event");
}

#[tokio::test]
async fn missing_connector_recycles_and_retries_once() {
    let runner = FakeRunner::new();
    let host = host(&runner, &[SLACK]);
    runner.script(reply(&["Read"], "blind"));
    runner.script(reply(&["Read", "mcp__claude_ai_Slack__read"], "fresh"));
    let event = run(&host, "w1", "watch").await;
    assert!(matches!(event, Event::Completed { ref text, .. } if text == "fresh"));
    assert_eq!(runner.recycled(), 1);
    assert_eq!(runner.unclaimed_replies(), 0);
    let status = host.connectors.status();
    assert_eq!(status["groups"]["Slack"]["status"], "ok");
    assert!(status["healed_at"].is_number());
}

#[tokio::test]
async fn still_missing_reports_once_and_backs_off() {
    let runner = FakeRunner::new();
    let host = host(&runner, &[SLACK]);
    for _ in 0..3 {
        runner.script(reply(&["Read"], "blind"));
    }
    let notice = "коннекторы claude.ai недоступны: Slack";
    let first = run(&host, "w1", "watch").await;
    assert!(matches!(first, Event::Failed { ref message, .. } if message == notice));
    assert_eq!(runner.recycled(), 1);
    assert_eq!(runner.unclaimed_replies(), 1);
    let second = run(&host, "w2", "watch").await;
    assert!(matches!(second, Event::Failed { ref message, .. } if message == notice));
    assert_eq!(runner.recycled(), 1);
    assert_eq!(runner.unclaimed_replies(), 0);
    assert_eq!(
        host.connectors.status()["groups"]["Slack"]["status"],
        "missing"
    );
}

#[tokio::test]
async fn channels_without_requirements_are_not_checked() {
    let runner = FakeRunner::new();
    let host = host(&runner, &[SLACK]);
    runner.script(reply(&[], "plain"));
    let event = run(&host, "a1", "app").await;
    assert!(matches!(event, Event::Completed { ref text, .. } if text == "plain"));
    assert_eq!(runner.recycled(), 0);
    assert_eq!(
        host.connectors.status()["groups"]["Slack"]["status"],
        "unchecked"
    );
}

#[tokio::test]
async fn missing_tool_report_triggers_a_bounded_heal() {
    let runner = FakeRunner::new();
    let host = host(&runner, &[SLACK]);
    host.connector_signal("watch", "нет инструмента Slack")
        .await;
    host.connector_signal("watch", "нет инструмента Slack")
        .await;
    host.connector_signal("app", "нет инструмента Slack").await;
    assert_eq!(runner.recycled(), 1);
    assert_eq!(
        host.connectors.status()["groups"]["Slack"]["status"],
        "missing"
    );
}

#[tokio::test]
async fn a_turn_without_connectors_is_cancelled_before_it_ends() {
    let runner = FakeRunner::new();
    let host = host(&runner, &[SLACK]);
    runner.script(FakeReply::Open(vec![Event::ToolsReported {
        tools: vec!["Read".into()],
    }]));
    runner.script(reply(&["Read", "mcp__claude_ai_Slack__read"], "fresh"));
    let event = tokio::time::timeout(Duration::from_secs(5), run(&host, "w1", "watch"))
        .await
        .expect("the blind turn is cancelled");
    assert!(matches!(event, Event::Completed { ref text, .. } if text == "fresh"));
}

#[tokio::test]
async fn a_completed_turn_clears_the_login_requirement() {
    let dir = tempfile::tempdir().expect("tempdir");
    let credentials = dir.path().join("credentials.json");
    std::fs::write(&credentials, "{}").expect("credentials");
    let runner = FakeRunner::new();
    let mut host = Arc::into_inner(host(&runner, &[])).expect("sole owner");
    host.login = Arc::new(LoginState::with_file(Some(credentials)));
    runner.script(FakeReply::Events(vec![Event::Failed {
        kind: FailureKind::Auth,
        message: "401 Unauthorized".into(),
    }]));
    run(&host, "a1", "app").await;
    assert_eq!(host.login.status(), LoginStatus::Required);
    runner.script(FakeReply::Text("fine".into()));
    run(&host, "a2", "app").await;
    assert_eq!(host.login.status(), LoginStatus::Ok);
}
