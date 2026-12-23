use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::api::{ApiState, router};
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::reload::{ConfigReload, Decision};
use agent_host::runner::BoxFuture;
use agent_host::store::Store;
use agent_host::watch::{Card, Delivery, RunError, Watches, mcp, text};
use agent_host::{InstanceConfig, Runner};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use home_chat::Chat;
use home_chat::model::{Role, SendRequest, Status};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

const START: i64 = 1_800_000_000_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const KEY: &str = "test-key";

fn persona() -> PathBuf {
    let dir = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(dir).unwrap().join("persona.md")
}

struct Shape<'a> {
    schedule: &'a str,
    prompt: &'a str,
    timezone: &'a str,
    extra_watch: bool,
    model: &'a str,
    extra_session: &'a str,
}

const SHAPE: Shape<'static> = Shape {
    schedule: "30m",
    prompt: "Collect the digest.",
    timezone: "UTC",
    extra_watch: false,
    model: "small",
    extra_session: "",
};

fn config_text(state_dir: &std::path::Path, shape: &Shape<'_>) -> String {
    let extra = if shape.extra_watch {
        let session = if shape.extra_session.is_empty() {
            String::new()
        } else {
            format!("    session: {}\n", shape.extra_session)
        };
        format!(
            "  - id: second\n    schedule: 1h\n    session_title: Second\n    prompt: Second watch.\n{session}"
        )
    } else {
        String::new()
    };
    format!(
        "instance: watch-runs
state_dir: {state}
persona_file: {persona}
channels:
  app: {{}}
runner:
  kind: fake
api:
  listen: 127.0.0.1:8642
  key_env: UNUSED
  completions_channel: app
  sessions_channel: app
write_tools:
  deny: [\"mcp__mail__send_*\"]
  allow_in:
    watch:digest.poll: [\"mcp__mail__send_*\"]
watches:
  - id: digest
    schedule: \"{schedule}\"
    timezone: {timezone}
    session_title: Digest
    prompt: {prompt}
    model: {model}
    timeout: 2s
    followup:
      after: 2h
      prompt: Re-check pending items.
    actions:
      - id: explain
        label: Explain
        prompt: Explain this item.
{extra}",
        state = state_dir.display(),
        persona = persona().display(),
        schedule = shape.schedule,
        timezone = shape.timezone,
        prompt = shape.prompt,
        model = shape.model,
    )
}

#[derive(Default)]
struct Recorder {
    cards: Mutex<Vec<Card>>,
    escalations: Mutex<Vec<String>>,
    next: AtomicI64,
}

impl Delivery for Recorder {
    fn card<'a>(&'a self, card: &'a Card) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            self.cards.lock().unwrap().push(card.clone());
            Some(self.next.fetch_add(1, Ordering::SeqCst) + 100)
        })
    }

    fn escalate<'a>(&'a self, text: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.escalations.lock().unwrap().push(text.to_owned());
        })
    }
}

struct Harness {
    dir: tempfile::TempDir,
    path: PathBuf,
    runner: Arc<FakeRunner>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    clock: Arc<AtomicI64>,
    recorder: Arc<Recorder>,
}

impl Harness {
    fn start() -> Self {
        Self::start_shape(&SHAPE)
    }

    fn start_shape(shape: &Shape<'_>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.yaml");
        std::fs::write(&path, config_text(dir.path(), shape)).unwrap();
        let config = Arc::new(InstanceConfig::load(&path).unwrap());
        let runner = FakeRunner::new();
        let host = Arc::new(Host::new(
            config,
            Arc::clone(&runner) as Arc<dyn Runner>,
            Arc::new(Store::in_memory().unwrap()),
        ));
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        let clock = Arc::new(AtomicI64::new(START));
        let ticking = Arc::clone(&clock);
        let watches = Watches::start(
            Arc::clone(&host),
            Arc::clone(&chat),
            Arc::new(move || ticking.load(Ordering::SeqCst)),
        )
        .unwrap();
        watches.set_tool_token("tool-token".to_owned());
        let _first = host.watches.set(Arc::clone(&watches));
        let recorder = Arc::new(Recorder::default());
        watches.set_delivery(Arc::clone(&recorder) as Arc<dyn Delivery>);
        Self {
            dir,
            path,
            runner,
            host,
            chat,
            watches,
            clock,
            recorder,
        }
    }

    fn reply(&self, report: &Value) {
        self.runner.script(FakeReply::Text(report.to_string()));
    }

    fn advance(&self, millis: i64) {
        self.clock.fetch_add(millis, Ordering::SeqCst);
    }

    fn next_run(&self) -> String {
        self.watches.statuses()[0].next_run.clone().unwrap()
    }

    fn reload(&self) -> Arc<ConfigReload> {
        let clock = Arc::clone(&self.clock);
        ConfigReload::new(
            Arc::clone(&self.host),
            self.path.clone(),
            Arc::new(move || clock.load(Ordering::SeqCst)),
            CancellationToken::new(),
        )
    }

    fn rewrite(&self, shape: &Shape<'_>) {
        std::fs::write(&self.path, config_text(self.dir.path(), shape)).unwrap();
    }

    fn texts(&self, session: &str) -> Vec<(Role, String)> {
        self.chat
            .recent(session, 50)
            .unwrap()
            .into_iter()
            .map(|message| (message.role, message.text))
            .collect()
    }

    fn send(&self, session: &str, client: &str, text: &str) -> String {
        self.chat
            .send(&SendRequest {
                client_id: client.to_owned(),
                session_id: Some(session.to_owned()),
                text: text.to_owned(),
                reply_to: None,
                attachments: Vec::new(),
            })
            .unwrap()
            .reply
            .id
    }

    async fn settled(&self, session: &str, reply: &str) -> String {
        for _ in 0..250 {
            if let Some(message) = self
                .chat
                .recent(session, 50)
                .unwrap()
                .into_iter()
                .find(|message| message.id == reply && message.status == Status::Done)
            {
                return message.text;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("reply {reply} did not settle");
    }
}

fn item(key: &str, status: &str) -> Value {
    json!({ "key": key, "title": format!("Item {key}"), "summary": "Short summary.", "status": status })
}

fn stamp(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .unwrap()
        .to_string()
}

async fn eventually(check: impl Fn() -> bool) {
    for _ in 0..250 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("condition not reached");
}

fn done_signal() -> (
    impl FnOnce(agent_host::watch::RunOutcome) -> BoxFuture<'static, ()> + Send + 'static,
    tokio::sync::oneshot::Receiver<agent_host::watch::RunOutcome>,
) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let done = move |outcome| -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let _sent = sender.send(outcome);
        })
    };
    (done, receiver)
}

#[tokio::test]
async fn a_started_run_is_reserved_before_it_spawns() {
    let harness = Harness::start();
    harness.runner.script(FakeReply::Hang);
    let (done, finished) = done_signal();
    harness.watches.start_run("digest", done).unwrap();
    assert!(harness.watches.statuses()[0].running);
    assert!(matches!(
        harness.watches.start_run("digest", |_| Box::pin(async {})),
        Err(RunError::Busy)
    ));
    assert!(matches!(
        harness.watches.run_scheduled("digest").await,
        Err(RunError::Busy)
    ));
    assert!(matches!(
        harness.watches.start_run("missing", |_| Box::pin(async {})),
        Err(RunError::Unknown)
    ));
    let outcome = finished.await.unwrap();
    assert!(!outcome.failures.is_empty());
    assert!(!harness.watches.statuses()[0].running);
}

#[tokio::test]
async fn the_run_command_lists_starts_and_reports_busy() {
    let harness = Harness::start();
    let list = harness.watches.run_command(None, |_| Box::pin(async {}));
    assert!(list.contains("digest — Digest: следующий запуск 20"));
    harness.runner.script(FakeReply::Hang);
    let summaries = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&summaries);
    let first = harness.watches.run_command(Some("digest"), move |summary| {
        Box::pin(async move { sink.lock().unwrap().push(summary) })
    });
    assert_eq!(first, "Запускаю наблюдение digest.");
    let second = harness
        .watches
        .run_command(Some("digest"), |_| Box::pin(async {}));
    assert_eq!(second, "Наблюдение digest уже выполняется.");
    assert!(harness.watches.run_list().contains(text::RUNNING_NOW_TEXT));
    assert_eq!(
        harness
            .watches
            .run_command(Some("nope"), |_| Box::pin(async {})),
        "Нет наблюдения nope."
    );
    eventually(|| !summaries.lock().unwrap().is_empty()).await;
    assert!(summaries.lock().unwrap()[0].contains("ошибкой"));
}

#[tokio::test]
async fn a_manual_run_keeps_the_schedule() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_scheduled("digest").await.unwrap();
    let planned = harness.next_run();
    assert_eq!(planned, stamp(START + 30 * MINUTE));
    harness.advance(10 * MINUTE);
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("digest").await.unwrap();
    assert_eq!(harness.next_run(), planned);
    let state = harness.watches.state("digest");
    assert_eq!(state.last_run, Some(START + 10 * MINUTE));
    assert_eq!(state.last_scheduled, Some(START));
    assert_eq!(state.last_tick, Some(START));
    assert_eq!(state.runs, 2);
}

#[tokio::test]
async fn a_manual_run_on_old_state_keeps_the_previous_anchor() {
    let harness = Harness::start();
    std::fs::write(
        harness.dir.path().join("watches/digest.json"),
        json!({ "last_run": START - 5 * MINUTE }).to_string(),
    )
    .unwrap();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("digest").await.unwrap();
    assert_eq!(
        harness.watches.state("digest").last_scheduled,
        Some(START - 5 * MINUTE)
    );
    assert_eq!(harness.next_run(), stamp(START + 25 * MINUTE));
}

#[tokio::test]
async fn an_interrupted_run_keeps_the_schedule_anchor() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_scheduled("digest").await.unwrap();
    harness.advance(40 * MINUTE);
    harness.runner.script(FakeReply::Hang);
    let watches = Arc::clone(&harness.watches);
    let running = tokio::spawn(async move { watches.run_scheduled("digest").await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    running.abort();
    let _aborted = running.await;
    let state = harness.watches.state("digest");
    assert_eq!(state.last_scheduled, Some(START));
    assert_eq!(state.runs, 1);
    assert!(!harness.watches.statuses()[0].running);
    assert_eq!(harness.next_run(), stamp(START + 30 * MINUTE));
}

#[tokio::test]
async fn a_manual_run_polls_with_due_followups_in_the_poll_channel() {
    let harness = Harness::start();
    harness.reply(&json!({
        "items": [item("p", "pending")],
        "sleep_until": stamp(START + 6 * HOUR),
    }));
    harness.watches.run_scheduled("digest").await.unwrap();
    harness.advance(3 * HOUR);
    harness.reply(&json!({ "items": [item("p", "done")] }));
    let outcome = harness.watches.run_now("digest").await.unwrap();
    assert_eq!(outcome.updated, 1);
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.starts_with("Collect the digest."));
    assert!(prompt.contains("Re-check pending items."));
    assert!(prompt.contains("\"due\":[\"p\"]"));
    assert_eq!(
        harness.runner.channels(),
        vec![
            "watch-digest.poll".to_owned(),
            "watch-digest.poll".to_owned()
        ]
    );
    let policies = agent_host::policy::resolve(&harness.host.config, &[]).unwrap();
    let poll = &policies["watch-digest.poll"];
    assert!(poll.allow.contains(&"mcp__mail__send_*".to_owned()));
    assert!(!poll.deny.contains(&"mcp__mail__send_*".to_owned()));
    let chat = &policies["watch-digest"];
    assert!(chat.deny.contains(&"mcp__mail__send_*".to_owned()));
    assert!(chat.allow.contains(&mcp::TOOL_PATTERN.to_owned()));
    assert!(
        policies["app"]
            .allow
            .contains(&mcp::TOOL_PATTERN.to_owned())
    );
}

#[tokio::test]
async fn cards_from_a_manual_run_carry_actions_and_reach_the_app() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [item("a", "new")], "notes": "One new item." }));
    harness.watches.run_now("digest").await.unwrap();
    let cards = harness.recorder.cards.lock().unwrap().clone();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        cards[0].actions[0],
        ("explain".to_owned(), "Explain".to_owned())
    );
    let texts = harness.texts("watch-digest");
    assert!(texts.iter().any(|(_, text)| text.starts_with("**Item a**")));
    assert!(texts.iter().all(|(_, text)| !text.contains('{')));
    let turn = harness.watches.action_turn(100, "explain").unwrap();
    assert_eq!(turn.shown.as_deref(), Some("Explain"));
    assert!(turn.text.contains("\"key\": \"a\""));
}

#[tokio::test]
async fn bad_or_empty_output_never_reaches_the_chat_as_json() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [] }));
    let outcome = harness.watches.run_now("digest").await.unwrap();
    assert_eq!(outcome.delivered, 0);
    assert!(outcome.failures.is_empty());
    let huge = format!("not json {}", "x".repeat(200_000));
    harness.runner.script(FakeReply::Text(huge));
    let outcome = harness.watches.run_now("digest").await.unwrap();
    assert_eq!(
        outcome.failures[0].kind,
        agent_host::watch::FailureCode::Unparsable
    );
    assert!(outcome.failures[0].detail.chars().count() <= 601);
    harness
        .runner
        .script(FakeReply::Text("{\"items\": [ {\"key\": ".to_owned()));
    let outcome = harness.watches.run_now("digest").await.unwrap();
    assert_eq!(outcome.delivered, 0);
    assert!(harness.recorder.cards.lock().unwrap().is_empty());
    for (_, text) in harness.texts("watch-digest") {
        assert!(!text.contains("\"items\""), "{text}");
        assert!(text.chars().count() < 2_000);
    }
    assert!(!harness.recorder.escalations.lock().unwrap().is_empty());
}

#[tokio::test]
async fn chat_in_the_watch_session_gets_the_note_and_renders_json_as_cards() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("digest").await.unwrap();
    harness.reply(&json!({ "items": [item("seen", "new")] }));
    harness.watches.run_now("digest").await.unwrap();
    harness.reply(&json!({ "items": [item("z", "new")], "notes": "Quiet day." }));
    let reply = harness.send("watch-digest", "c-1", "what is new?");
    let text = harness.settled("watch-digest", &reply).await;
    assert!(text.starts_with("**Item z**"));
    assert!(text.contains("Quiet day."));
    assert!(!text.contains('{'));
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.contains("scheduled watch \"digest\" (Digest)"));
    assert!(prompt.contains("watch_run"));
    assert!(prompt.contains("- Item seen"));
    assert!(prompt.ends_with("what is new?"));
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-digest")
    );
    harness
        .runner
        .script(FakeReply::Text("Plain answer {with braces}.".to_owned()));
    let reply = harness.send("watch-digest", "c-2", "and?");
    assert_eq!(
        harness.settled("watch-digest", &reply).await,
        "Plain answer {with braces}."
    );
}

#[tokio::test]
async fn other_sessions_get_no_watch_note() {
    let harness = Harness::start();
    harness.runner.script(FakeReply::Text("hi".to_owned()));
    let reply = harness.send("main", "c-1", "hello");
    assert_eq!(harness.settled("main", &reply).await, "hi");
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert_eq!(prompt, "hello");
}

#[tokio::test]
async fn the_app_run_command_runs_the_watch_without_the_model() {
    let harness = Harness::start();
    let reply = harness.send("main", "c-1", "/run");
    let list = harness.settled("main", &reply).await;
    assert!(list.contains("digest — Digest"));
    assert!(harness.runner.prompts().is_empty());
    harness.reply(&json!({ "items": [item("n", "new")] }));
    let reply = harness.send("main", "c-2", "/run digest");
    assert_eq!(
        harness.settled("main", &reply).await,
        "Запускаю наблюдение digest."
    );
    eventually(|| {
        harness
            .texts("watch-digest")
            .iter()
            .any(|(_, text)| text.starts_with("Наблюдение digest: новых 1"))
    })
    .await;
    assert_eq!(harness.runner.prompts().len(), 1);
    let reply = harness.send("main", "c-3", "/run nope");
    assert_eq!(
        harness.settled("main", &reply).await,
        "Нет наблюдения nope."
    );
}

#[tokio::test]
async fn watch_tools_list_and_start_runs() {
    let harness = Harness::start();
    let listed = harness.watches.call_tool("watch_list", &json!({})).unwrap();
    assert_eq!(listed["watches"][0]["id"], "digest");
    harness.runner.script(FakeReply::Hang);
    let started = harness
        .watches
        .call_tool("watch_run", &json!({ "id": "digest" }))
        .unwrap();
    assert_eq!(started["status"], "started");
    assert_eq!(started["session"], "watch-digest");
    let busy = harness
        .watches
        .call_tool("watch_run", &json!({ "id": "digest" }))
        .unwrap();
    assert_eq!(busy["status"], "busy");
    assert!(
        harness
            .watches
            .call_tool("watch_run", &json!({ "id": "nope" }))
            .is_err()
    );
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let mut headers = axum::http::HeaderMap::new();
    let denied = mcp::handle(
        Some(Arc::clone(&harness.watches)),
        &headers,
        request.as_bytes(),
    );
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    headers.insert(
        axum::http::header::AUTHORIZATION,
        "Bearer tool-token".parse().unwrap(),
    );
    let allowed = mcp::handle(
        Some(Arc::clone(&harness.watches)),
        &headers,
        request.as_bytes(),
    );
    let body = allowed.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["result"]["tools"][1]["name"], "watch_run");
}

#[tokio::test]
async fn the_builtin_watch_server_is_registered_on_the_api_port() {
    let harness = Harness::start();
    let mut config = (*harness.host.config).clone();
    mcp::register(&mut config, "secret");
    let server = &config.mcp_servers[mcp::SERVER];
    assert_eq!(server.url, "http://127.0.0.1:8642/mcp/watches");
    assert!(server.builtin);
    assert!(config.validate().is_ok());
    let text = config_text(harness.dir.path(), &SHAPE).replace(
        "runner:\n",
        "mcp_servers:\n  watches: { url: \"http://192.0.2.1/mcp\" }\nrunner:\n",
    );
    assert!(InstanceConfig::parse(&text, harness.dir.path()).is_err());
}

async fn call(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

fn post(uri: &str, body: &Value) -> Request<Body> {
    Request::post(uri)
        .header("authorization", format!("Bearer {KEY}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_api_starts_runs_and_mirrors_external_turns_into_the_app() {
    let harness = Harness::start();
    let api = harness.host.config.api.clone().unwrap();
    let app = router(ApiState::with_chat(
        Arc::clone(&harness.host),
        api,
        KEY.to_owned(),
        Arc::clone(&harness.chat),
    ));
    let unauthorized = Request::post("/api/watches/digest/run")
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app, unauthorized).await.0, StatusCode::UNAUTHORIZED);
    harness.reply(&json!({ "items": [item("w", "new")] }));
    let (status, body) = call(&app, post("/api/watches/digest/run?wait=true", &json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["outcome"]["delivered"], 1);
    harness.runner.script(FakeReply::Hang);
    let (status, body) = call(&app, post("/api/watches/digest/run", &json!({}))).await;
    assert_eq!(
        (status, body["status"].clone()),
        (StatusCode::ACCEPTED, json!("started"))
    );
    let (status, _) = call(&app, post("/api/watches/digest/run", &json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(&app, post("/api/watches/nope/run", &json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let listed = Request::get("/api/watches")
        .header("authorization", format!("Bearer {KEY}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&app, listed).await.1["data"][0]["running"], true);
    eventually(|| harness.runner.unclaimed_replies() == 0).await;

    let _created = harness.host.store.create("main", "test", None);
    let _session = harness.chat.ensure_system_session(
        &home_chat::SystemSession {
            id: "main".to_owned(),
            title: "Main".to_owned(),
        },
        home_chat::model::SessionKind::Watch,
    );
    harness
        .runner
        .script(FakeReply::Text("From the API.".to_owned()));
    let response = app
        .clone()
        .oneshot(post(
            "/api/sessions/main/chat/stream",
            &json!({ "message": "ping from a script" }),
        ))
        .await
        .unwrap();
    let _drained = response.into_body().collect().await.unwrap();
    let texts = harness.texts("main");
    assert_eq!(
        texts,
        vec![
            (Role::User, "ping from a script".to_owned()),
            (Role::Assistant, "From the API.".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_config_reload_swaps_schedule_prompt_and_timezone() {
    let harness = Harness::start();
    let reload = harness.reload();
    let before = reload.status();
    assert!(matches!(reload.check(), Decision::Unchanged));
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_scheduled("digest").await.unwrap();
    assert_eq!(harness.next_run(), stamp(START + 30 * MINUTE));
    harness.rewrite(&Shape {
        schedule: "0 20 * * *",
        prompt: "Collect the evening digest.",
        timezone: "Asia/Almaty",
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Live { .. }));
    let watch = harness.watches.config("digest").unwrap();
    assert_eq!(watch.timezone.as_deref(), Some("Asia/Almaty"));
    let after = reload.status();
    assert_ne!(after["revision"], before["revision"]);
    assert!(after["error"].is_null());
    assert!(after["restart_pending"].is_null());
    let next: jiff::Timestamp = harness.next_run().parse().unwrap();
    let local = next.to_zoned(jiff::tz::TimeZone::get("Asia/Almaty").unwrap());
    assert_eq!((local.hour(), local.minute()), (20, 0));
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("digest").await.unwrap();
    assert!(
        harness
            .runner
            .prompts()
            .last()
            .unwrap()
            .starts_with("Collect the evening digest.")
    );
}

#[tokio::test]
async fn a_config_reload_recomputes_next_run_with_schedulers_running() {
    let harness = Harness::start();
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_scheduled("digest").await.unwrap();
    let stop = CancellationToken::new();
    harness.watches.spawn(&stop);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let reload = harness.reload();
    harness.rewrite(&Shape {
        schedule: "1m",
        prompt: "Changed prompt.",
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Live { .. }));
    assert_eq!(harness.next_run(), stamp(START + MINUTE));
    assert_eq!(
        harness.watches.config("digest").unwrap().prompt,
        "Changed prompt."
    );
    stop.cancel();
}

#[tokio::test]
async fn a_config_reload_restarts_for_added_removed_or_retuned_watches() {
    let harness = Harness::start();
    let reload = harness.reload();
    harness.rewrite(&Shape {
        extra_watch: true,
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Restart(_)));
    assert!(reload.status()["restart_pending"].is_string());
    assert_eq!(harness.watches.configs().len(), 1);

    let harness = Harness::start();
    let reload = harness.reload();
    harness.rewrite(&Shape {
        model: "large",
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Restart(_)));

    let harness = Harness::start();
    let reload = harness.reload();
    let text =
        config_text(harness.dir.path(), &SHAPE).replace("  app: {}\n", "  app: {}\n  other: {}\n");
    std::fs::write(&harness.path, text).unwrap();
    assert!(matches!(reload.check(), Decision::Restart(_)));
}

#[tokio::test]
async fn a_broken_config_keeps_the_old_one_and_reports_it() {
    let harness = Harness::start();
    let reload = harness.reload();
    let revision = reload.status()["revision"].clone();
    std::fs::write(&harness.path, "instance: [broken").unwrap();
    assert!(matches!(reload.check(), Decision::Invalid(_)));
    assert!(matches!(reload.check(), Decision::Unchanged));
    let status = reload.status();
    assert!(status["error"].is_string());
    assert_eq!(status["revision"], revision);
    assert_eq!(
        harness.watches.config("digest").unwrap().prompt,
        "Collect the digest."
    );
    harness.rewrite(&Shape {
        schedule: "not a schedule",
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Invalid(_)));
    harness.rewrite(&SHAPE);
    assert!(matches!(reload.check(), Decision::Unchanged));
    assert!(reload.status()["error"].is_null());
}

#[tokio::test]
async fn a_run_in_flight_finishes_with_its_own_config() {
    let harness = Harness::start();
    harness.runner.script(FakeReply::Hang);
    let (done, finished) = done_signal();
    harness.watches.start_run("digest", done).unwrap();
    eventually(|| !harness.runner.prompts().is_empty()).await;
    let reload = harness.reload();
    harness.rewrite(&Shape {
        prompt: "Reloaded prompt.",
        ..SHAPE
    });
    assert!(matches!(reload.check(), Decision::Live { .. }));
    let _outcome = finished.await.unwrap();
    assert!(harness.runner.prompts()[0].starts_with("Collect the digest."));
    harness.reply(&json!({ "items": [] }));
    harness.watches.run_now("digest").await.unwrap();
    assert!(harness.runner.prompts()[1].starts_with("Reloaded prompt."));
}

const SHARED: Shape<'static> = Shape {
    extra_watch: true,
    extra_session: "watch-digest",
    ..SHAPE
};

#[tokio::test]
async fn quiet_runs_and_model_notes_stay_out_of_the_chat() {
    let harness = Harness::start();
    let summaries = |harness: &Harness| -> Vec<String> {
        harness
            .texts("watch-digest")
            .into_iter()
            .map(|(_, text)| text)
            .filter(|text| text.starts_with("Наблюдение digest"))
            .collect()
    };
    harness.reply(&json!({ "items": [item("a", "new")], "notes": "Looked at 40 threads." }));
    harness.watches.run_now("digest").await.unwrap();
    let texts = harness.texts("watch-digest");
    assert!(texts.iter().any(|(_, text)| text.starts_with("**Item a**")));
    assert!(
        texts
            .iter()
            .all(|(_, text)| !text.contains("Looked at 40 threads.") && !text.contains("Заметки")),
        "{texts:?}"
    );
    assert_eq!(
        harness.watches.statuses()[0].last_notes.as_deref(),
        Some("Looked at 40 threads.")
    );

    harness.reply(&json!({ "items": [item("a", "new")], "notes": "Nothing new." }));
    harness
        .watches
        .start_run("digest", harness.watches.post_summary("digest"))
        .unwrap();
    eventually(|| {
        harness.watches.statuses()[0].runs == 2 && !harness.watches.statuses()[0].running
    })
    .await;
    harness.reply(&json!({ "items": [] }));
    let reply = harness.send("main", "c-1", "/run digest");
    harness.settled("main", &reply).await;
    eventually(|| {
        harness.watches.statuses()[0].runs == 3 && !harness.watches.statuses()[0].running
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(summaries(&harness).is_empty(), "{:?}", summaries(&harness));
    assert_eq!(harness.watches.statuses()[0].last_notes, None);

    harness.reply(&json!({ "items": [item("p", "pending")] }));
    harness
        .watches
        .start_run("digest", harness.watches.post_summary("digest"))
        .unwrap();
    eventually(|| summaries(&harness).len() == 1).await;
    assert_eq!(
        summaries(&harness)[0],
        "Наблюдение digest: новых 1, ожидают 1."
    );

    harness.reply(&json!({ "items": [item("p", "pending")] }));
    harness
        .watches
        .start_run("digest", harness.watches.post_summary("digest"))
        .unwrap();
    eventually(|| summaries(&harness).len() == 2).await;
    assert_eq!(
        summaries(&harness)[1],
        "Наблюдение digest: новых 0, ожидают 1."
    );

    harness
        .runner
        .script(FakeReply::Text("not json".to_owned()));
    harness
        .watches
        .start_run("digest", harness.watches.post_summary("digest"))
        .unwrap();
    eventually(|| summaries(&harness).len() == 3).await;
    assert!(
        summaries(&harness)[2].contains("ошибк"),
        "{:?}",
        summaries(&harness)
    );
    assert!(!harness.recorder.escalations.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_watch_can_deliver_into_another_watch_session() {
    let harness = Harness::start_shape(&SHARED);
    assert!(harness.chat.session("watch-second").is_err());
    let second = harness.watches.config("second").unwrap();
    assert_eq!(second.session(), "watch-digest");
    assert_eq!(second.own_session(), "watch-second");
    assert_eq!(
        harness.watches.owner_of("watch-digest").unwrap().id,
        "digest"
    );
    assert!(harness.watches.owner_of("watch-second").is_none());

    harness.reply(&json!({ "items": [item("s", "new")], "notes": "n" }));
    harness
        .watches
        .start_run("second", harness.watches.post_summary("second"))
        .unwrap();
    eventually(|| {
        harness
            .texts("watch-digest")
            .iter()
            .any(|(_, text)| text == "Наблюдение second: новых 1, ожидают 0.")
    })
    .await;
    assert!(
        harness
            .texts("watch-digest")
            .iter()
            .any(|(_, text)| text.starts_with("**Item s**"))
    );
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-second")
    );
    assert!(
        harness
            .host
            .store
            .get("watch-second-run-0")
            .unwrap()
            .is_none()
    );

    harness.reply(&json!({ "items": [item("z", "new")] }));
    let reply = harness.send("watch-digest", "c-1", "news?");
    let text = harness.settled("watch-digest", &reply).await;
    assert!(text.starts_with("**Item z**"), "{text}");
    assert_eq!(
        harness.runner.channels().last().map(String::as_str),
        Some("watch-digest")
    );
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.contains("scheduled watch \"digest\" (Digest)"));
    assert!(prompt.contains("watch \"second\" (Second) also posts"));
    assert!(prompt.contains("- Item s"));

    let reply = harness.send("main", "c-2", "/run second");
    harness.settled("main", &reply).await;
    let listed = harness.watches.call_tool("watch_list", &json!({})).unwrap();
    assert_eq!(listed["watches"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn orphaned_watch_sessions_are_retired_on_start() {
    let harness = Harness::start_shape(&SHARED);
    harness
        .chat
        .ensure_system_session(
            &home_chat::SystemSession {
                id: "watch-second".to_owned(),
                title: "Second".to_owned(),
            },
            home_chat::model::SessionKind::Watch,
        )
        .unwrap();
    harness
        .chat
        .ensure_system_session(
            &home_chat::SystemSession {
                id: "watch-removed".to_owned(),
                title: "Removed".to_owned(),
            },
            home_chat::model::SessionKind::Watch,
        )
        .unwrap();
    harness.chat.post("watch-removed", "old card").unwrap();
    agent_host::conversations::retire_orphans(&harness.host.config, &harness.chat);
    let active: Vec<String> = harness
        .chat
        .sessions(false)
        .unwrap()
        .sessions
        .into_iter()
        .map(|session| session.id)
        .collect();
    assert!(active.contains(&"watch-digest".to_owned()), "{active:?}");
    assert!(!active.contains(&"watch-second".to_owned()), "{active:?}");
    assert!(!active.contains(&"watch-removed".to_owned()), "{active:?}");
    assert_eq!(harness.texts("watch-removed")[0].1, "old card");
    harness.chat.delete_session("watch-removed").unwrap();
    assert!(harness.chat.delete_session("watch-digest").is_err());
}

#[tokio::test]
async fn adding_or_removing_a_session_redirect_restarts_on_reload() {
    let plain = Shape {
        extra_watch: true,
        ..SHAPE
    };
    let harness = Harness::start_shape(&plain);
    let reload = harness.reload();
    harness.rewrite(&SHARED);
    match reload.check() {
        Decision::Restart(reason) => assert!(reason.contains("session"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(harness.watches.config("second").unwrap().session.is_none());

    let harness = Harness::start_shape(&SHARED);
    let reload = harness.reload();
    harness.rewrite(&plain);
    assert!(matches!(reload.check(), Decision::Restart(_)));

    let harness = Harness::start_shape(&SHARED);
    let reload = harness.reload();
    harness.rewrite(&Shape {
        schedule: "45m",
        ..SHARED
    });
    assert!(matches!(reload.check(), Decision::Live { .. }));
    assert_eq!(
        harness.watches.config("second").unwrap().session(),
        "watch-digest"
    );
}

#[tokio::test]
async fn a_state_that_cannot_be_saved_does_not_repeat_runs_or_cards() {
    let harness = Harness::start();
    std::fs::create_dir(harness.dir.path().join("watches/digest.json.tmp")).unwrap();
    for _ in 0..2 {
        harness.reply(&json!({ "items": [item("a", "new")] }));
        harness.watches.run_scheduled("digest").await.unwrap();
        assert_eq!(
            harness.next_run(),
            stamp(harness.clock.load(Ordering::SeqCst) + 30 * MINUTE)
        );
        harness.advance(30 * MINUTE);
    }
    assert_eq!(harness.recorder.cards.lock().unwrap().len(), 1);
    let escalations = harness.recorder.escalations.lock().unwrap().clone();
    assert_eq!(escalations.len(), 1, "{escalations:?}");
    let start = text::STATE_UNSAVED_TEXT.split('{').next().unwrap();
    assert!(escalations[0].contains(start), "{escalations:?}");
}

#[tokio::test]
async fn a_damaged_state_file_is_kept_aside_and_reported_once() {
    let harness = Harness::start();
    let path = harness.dir.path().join("watches/digest.json");
    std::fs::write(&path, "{\"runs\": 7, \"seen\": [").unwrap();
    for _ in 0..2 {
        harness.reply(&json!({ "items": [] }));
        harness.watches.run_now("digest").await.unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(path.with_extension("json.damaged")).unwrap(),
        "{\"runs\": 7, \"seen\": ["
    );
    let escalations = harness.recorder.escalations.lock().unwrap().clone();
    assert_eq!(escalations.len(), 1, "{escalations:?}");
    let start = text::STATE_DAMAGED_TEXT.split('{').next().unwrap();
    assert!(escalations[0].contains(start), "{escalations:?}");
    assert_eq!(harness.watches.state("digest").runs, 2);
}

#[tokio::test]
async fn one_problem_in_other_words_is_reported_once() {
    let harness = Harness::start();
    for (source, detail) in [
        ("calendar", "the calendar did not answer"),
        ("Calendar", "no answer from the calendar for 10 s"),
        ("mail", "no answer from mail"),
    ] {
        harness.reply(&json!({
            "items": [],
            "problems": [{ "kind": "other", "source": source, "detail": detail }],
        }));
        harness.watches.run_now("digest").await.unwrap();
    }
    let escalations = harness.recorder.escalations.lock().unwrap().clone();
    assert_eq!(escalations.len(), 2, "{escalations:?}");
    assert!(escalations[1].contains("no answer from mail"));
}

#[tokio::test]
async fn a_changed_prompt_file_restarts_only_with_a_valid_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.yaml");
    let prompt = dir.path().join("app.md");
    let text =
        config_text(dir.path(), &SHAPE).replace("  app: {}\n", "  app:\n    prompt_file: app.md\n");
    std::fs::write(&prompt, "Old prompt.").unwrap();
    std::fs::write(&path, &text).unwrap();
    let host = Arc::new(Host::new(
        Arc::new(InstanceConfig::load(&path).unwrap()),
        FakeRunner::new() as Arc<dyn Runner>,
        Arc::new(Store::in_memory().unwrap()),
    ));
    let reload = ConfigReload::new(
        host,
        path.clone(),
        Arc::new(|| START),
        CancellationToken::new(),
    );
    assert!(matches!(reload.check(), Decision::Unchanged));
    std::fs::write(&prompt, "New prompt.").unwrap();
    std::fs::write(&path, "instance: [broken").unwrap();
    assert!(matches!(reload.check(), Decision::Invalid(_)));
    assert!(matches!(reload.check(), Decision::Unchanged));
    std::fs::write(&path, &text).unwrap();
    assert!(matches!(reload.check(), Decision::Restart(_)));
    std::fs::remove_file(&prompt).unwrap();
    assert!(matches!(reload.check(), Decision::Invalid(_)));
}
