use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::api::{self, ApiState};
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient, TelegramDelivery};
use agent_host::tracks::{self, TrackStore, Tracks};
use agent_host::watch::{self, Watches};
use agent_host::{InstanceConfig, Runner};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::routing::post;
use home_chat::model::{Message, SendRequest};
use home_chat::palette::SessionHeader;
use home_chat::{Chat, Event};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

const OWNER: i64 = 4242;
const KEY: &str = "palette-test-key";
const SEND_PATTERN: &str = "mcp__account_chat__send_*";
const NOW: i64 = 1_800_000_000_000;

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

fn config_text(state_dir: &std::path::Path) -> String {
    format!(
        "instance: palette-test
state_dir: {}
persona_file: persona.md
channels:
  telegram: {{ process: warm }}
  app: {{}}
runner:
  kind: fake
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: app
  sessions_channel: app
telegram:
  token_env: UNUSED_TOKEN
  owner_id_env: UNUSED_OWNER
  channel: telegram
tracks:
  listen: 127.0.0.1:0
  session_title: Tracks
write_tools:
  deny: [\"{SEND_PATTERN}\"]
  allow_in:
    action:reply: [\"{SEND_PATTERN}\"]
watches:
  - id: inbox
    schedule: 30m
    session_title: Inbox watch
    prompt: Check the inbox.
    actions:
      - id: draft
        label: Draft a reply
        prompt: Draft a reply to this item.
        confirm: true
      - id: explain
        label: Explain
        prompt: Explain this item in two sentences.
",
        state_dir.display()
    )
}

#[derive(Default)]
struct FakeApi {
    updates: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
    called: Notify,
    pushed: Notify,
}

impl FakeApi {
    async fn next_updates(&self) -> Vec<Value> {
        loop {
            let pushed = self.pushed.notified();
            tokio::pin!(pushed);
            pushed.as_mut().enable();
            let ready: Vec<Value> = self.updates.lock().unwrap().drain(..).collect();
            if !ready.is_empty() {
                return ready;
            }
            pushed.await;
        }
    }

    async fn until(&self, check: impl Fn(&Self) -> bool) {
        loop {
            let called = self.called.notified();
            tokio::pin!(called);
            called.as_mut().enable();
            if check(self) {
                return;
            }
            called.await;
        }
    }

    fn calls(&self, method: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == method)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn edits_of(&self, message: i64) -> Vec<Value> {
        self.calls("editMessageText")
            .into_iter()
            .filter(|body| body["message_id"] == message)
            .collect()
    }

    fn push(&self, update: Value) {
        self.updates.lock().unwrap().push_back(update);
        self.pushed.notify_waiters();
    }
}

async fn bot_api(
    State(api): State<Arc<FakeApi>>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if method == "getUpdates" {
        return Json(json!({ "ok": true, "result": api.next_updates().await }));
    }
    let result = if method == "sendMessage" {
        let mut next = api.next_message.lock().unwrap();
        *next += 1;
        json!({ "message_id": *next })
    } else {
        json!(true)
    };
    api.calls.lock().unwrap().push((method, body));
    api.called.notify_waiters();
    Json(json!({ "ok": true, "result": result }))
}

async fn collect_until(
    events: &mut broadcast::Receiver<Event>,
    done: impl Fn(&[Event]) -> bool,
) -> Vec<Event> {
    let mut seen = Vec::new();
    while !done(&seen) {
        seen.push(events.recv().await.unwrap());
    }
    seen
}

fn headers_of(events: &[Event]) -> Vec<SessionHeader> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Header(header) => Some((**header).clone()),
            _ => None,
        })
        .collect()
}

fn run_finished(events: &[Event]) -> bool {
    headers_of(events)
        .iter()
        .skip_while(|header| !header.running)
        .any(|header| !header.running)
}

fn message_seen(events: &[Event], matches: impl Fn(&Message) -> bool) -> bool {
    events
        .iter()
        .any(|event| matches!(event, Event::Message(message) if matches(message)))
}

fn press(id: &str, card: i64, data: &str) -> Value {
    json!({
        "update_id": 1000,
        "callback_query": {
            "id": id,
            "from": { "id": OWNER },
            "data": data,
            "message": { "message_id": card, "chat": { "id": OWNER, "type": "private" } },
        },
    })
}

struct Harness {
    _dir: tempfile::TempDir,
    runner: Arc<FakeRunner>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    tracks: Arc<Tracks>,
    api: Arc<FakeApi>,
    app: axum::Router,
    stop: CancellationToken,
}

impl Harness {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = InstanceConfig::parse(
            &config_text(dir.path()),
            &std::fs::canonicalize(instance_dir()).unwrap(),
        )
        .unwrap();
        tracks::register(&mut config, "tracks-token");
        let config = Arc::new(config);
        let runner = FakeRunner::new();
        let dyn_runner: Arc<dyn Runner> = Arc::clone(&runner) as Arc<dyn Runner>;
        let host = Arc::new(Host::new(
            Arc::clone(&config),
            dyn_runner,
            Arc::new(Store::in_memory().unwrap()),
        ));
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        let clock: watch::Clock = Arc::new(|| 1_800_000_000_000);
        let watches =
            Watches::start(Arc::clone(&host), Arc::clone(&chat), Arc::clone(&clock)).unwrap();
        let tracks = Tracks::with_store(
            Arc::clone(&host),
            Arc::clone(&chat),
            TrackStore::in_memory().unwrap(),
            "tracks-token".to_owned(),
            clock,
        )
        .unwrap();
        let _tracks = host.tracks.set(Arc::clone(&tracks));
        let _watches = host.watches.set(Arc::clone(&watches));
        let api = Arc::new(FakeApi::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new()
            .route("/{bot}/{method}", post(bot_api))
            .with_state(Arc::clone(&api));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = TelegramClient::new(&base, "TEST-TOKEN", None, Duration::ZERO).unwrap();
        let bot = TelegramBot::new(
            client,
            Arc::clone(&host),
            Arc::clone(&chat),
            BotOptions {
                owner: OWNER,
                channel: "telegram".to_owned(),
                commands: Vec::new(),
                runner_commands: Vec::new(),
                quote_context: true,
                poll_timeout: Duration::ZERO,
                edit_interval: Duration::ZERO,
            },
        );
        watches.set_delivery(Arc::new(TelegramDelivery::new(bot.client(), OWNER)));
        tracks.set_delivery(Arc::new(TelegramDelivery::new(bot.client(), OWNER)));
        let bot = bot
            .with_watches(Arc::clone(&watches))
            .with_tracks(Arc::clone(&tracks));
        let stop = CancellationToken::new();
        tokio::spawn(bot.run(stop.clone()));
        let api_config = config.api.clone().unwrap();
        let app = api::router(ApiState::with_chat(
            Arc::clone(&host),
            api_config,
            KEY.to_owned(),
            Arc::clone(&chat),
        ));
        Self {
            _dir: dir,
            runner,
            host,
            chat,
            watches,
            tracks,
            api,
            app,
            stop,
        }
    }

    async fn post(&self, uri: &str, key: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json");
        if let Some(key) = key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        let request = request
            .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Harness {
    async fn get(&self, uri: &str, key: Option<&str>) -> (StatusCode, Value) {
        let mut request = Request::builder().method("GET").uri(uri);
        if let Some(key) = key {
            request = request.header("authorization", format!("Bearer {key}"));
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn last_assistant(&self, session: &str) -> Message {
        self.chat
            .recent(session, 50)
            .unwrap()
            .into_iter()
            .rev()
            .find(|message| message.role == home_chat::model::Role::Assistant)
            .unwrap()
    }
}

fn item(key: &str) -> Value {
    json!({ "key": key, "title": format!("Item {key}"), "summary": "s", "status": "new" })
}

fn names(list: &Value) -> Vec<String> {
    list["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|command| command["name"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn the_command_endpoint_needs_the_key_and_a_known_session() {
    let harness = Harness::start().await;
    let (status, _) = harness
        .get("/api/chat/sessions/watch-inbox/commands", None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = harness
        .get("/api/chat/sessions/missing/commands", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "chat_session_not_found");
    let (status, body) = harness
        .get("/api/chat/sessions/watch-inbox/commands", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names(&body), ["run", "sync", "new", "chats"]);
    let run = &body["commands"][0];
    assert_eq!(run["description"], "Запустить наблюдение");
    assert_eq!(run["args"], "[наблюдение]");
    assert_eq!(run["options"][0]["value"], "inbox");
    assert_eq!(run["options"][0]["label"], "Inbox watch");
    assert!(run["options"][0]["nextRun"].as_i64().unwrap() >= NOW);
    assert!(body["commands"][1].get("args").is_none());
    let (status, header) = harness
        .get("/api/chat/sessions/missing/header", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(header["code"], "chat_session_not_found");
    let (status, _) = harness.get("/api/chat/sessions/tracks/header", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_command_list_follows_the_instance() {
    let dir = tempfile::tempdir().unwrap();
    let text = format!(
        "instance: bare\nstate_dir: {}\npersona_file: persona.md\nchannels:\n  app: {{}}\nrunner:\n  kind: fake\napi:\n  listen: 127.0.0.1:0\n  key_env: UNUSED\n  completions_channel: app\n  sessions_channel: app\n",
        dir.path().display()
    );
    let config =
        InstanceConfig::parse(&text, &std::fs::canonicalize(instance_dir()).unwrap()).unwrap();
    assert!(config.serves_chat("app"));
    assert!(!config.serves_chat("watch-inbox"));
    let runner: Arc<dyn Runner> = FakeRunner::new();
    let host = Host::new(
        Arc::new(config),
        runner,
        Arc::new(Store::in_memory().unwrap()),
    );
    let list = agent_host::palette::command_list(&host, "main");
    let names: Vec<&str> = list
        .commands
        .iter()
        .map(|command| command.name.as_str())
        .collect();
    assert_eq!(names, ["new", "chats"]);
    let harness = Harness::start().await;
    assert!(harness.host.config.serves_chat("telegram"));
    assert!(harness.host.config.serves_chat("app"));
}

#[tokio::test]
async fn watch_and_tracks_headers_describe_the_session() {
    let harness = Harness::start().await;
    let (status, body) = harness
        .get("/api/chat/sessions/watch-inbox/header", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::OK);
    let header = &body["header"];
    assert_eq!(header["kind"], "watch");
    assert_eq!(header["sessionId"], "watch-inbox");
    assert_eq!(header["title"], "Inbox watch");
    assert_eq!(header["running"], false);
    assert!(header["nextRun"].as_i64().unwrap() >= NOW);
    assert_eq!(header["actions"][0]["kind"], "run");
    assert_eq!(header["actions"][0]["label"], "Запустить сейчас");
    assert_eq!(header["actions"][0]["watchId"], "inbox");
    let (_, tracks) = harness
        .get("/api/chat/sessions/tracks/header", Some(KEY))
        .await;
    assert_eq!(tracks["header"]["kind"], "tracks");
    assert_eq!(tracks["header"]["counts"].as_array().unwrap().len(), 3);
    assert_eq!(tracks["header"]["counts"][0]["label"], "Ждут меня");
    assert_eq!(tracks["header"]["actions"][0]["kind"], "sync");
    assert_eq!(tracks["header"]["actions"][0]["label"], "Синхронизировать");
    let session = harness
        .chat
        .create_session(&home_chat::model::CreateSession::default())
        .unwrap();
    let (status, plain) = harness
        .get(
            &format!("/api/chat/sessions/{}/header", session.id),
            Some(KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(plain, json!({}));
}

#[tokio::test]
async fn a_watch_run_pushes_header_updates_and_a_second_run_is_refused() {
    let harness = Harness::start().await;
    let mut events = harness.chat.subscribe();
    harness
        .runner
        .script(FakeReply::Text(json!({ "items": [item("a")] }).to_string()));
    let (status, body) = harness
        .post("/api/watches/inbox/run", Some(KEY), None)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(body["status"], "started");
    let events = collect_until(&mut events, |seen| {
        run_finished(seen) && message_seen(seen, |message| !message.suggestions.is_empty())
    })
    .await;
    assert_eq!(harness.watches.statuses()[0].runs, 1);
    assert!(!harness.watches.statuses()[0].running);
    let seen = headers_of(&events);
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(seen[0].running);
    assert!(!seen.last().unwrap().running);
    assert!(seen.iter().all(|header| header.session_id == "watch-inbox"));
    let summary = harness.last_assistant("watch-inbox");
    let labels: Vec<&str> = summary
        .suggestions
        .iter()
        .map(|suggestion| suggestion.label.as_str())
        .collect();
    assert_eq!(labels, ["Показать ещё", "Запустить снова"]);
    assert_eq!(summary.suggestions[1].text, "/run inbox");
    harness.runner.script(FakeReply::Hang);
    let (status, _) = harness
        .post("/api/watches/inbox/run", Some(KEY), None)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, busy) = harness
        .post("/api/watches/inbox/run", Some(KEY), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(busy["status"], "busy");
    let (_, header) = harness
        .get("/api/chat/sessions/watch-inbox/header", Some(KEY))
        .await;
    assert_eq!(header["header"]["running"], true);
}

#[tokio::test]
async fn tracks_changes_and_sync_push_the_tracks_header() {
    let harness = Harness::start().await;
    let mut events = harness.chat.subscribe();
    harness
        .tracks
        .call_tool(
            "track_upsert",
            &json!({ "title": "Release", "status": "waiting_me", "source": "chat:1" }),
        )
        .await
        .unwrap();
    let seen = headers_of(&collect_until(&mut events, |seen| !headers_of(seen).is_empty()).await);
    assert_eq!(seen[0].counts[0].count, 1);
    harness
        .chat
        .send(&SendRequest {
            client_id: "sync-1".to_owned(),
            session_id: Some("tracks".to_owned()),
            text: "/sync".to_owned(),
            reply_to: None,
            attachments: Vec::new(),
        })
        .unwrap();
    let events = collect_until(&mut events, |seen| {
        run_finished(seen)
            && message_seen(seen, |message| message.text == "Синхронизирую треки.")
            && message_seen(seen, |message| message.card.is_some())
    })
    .await;
    let seen = headers_of(&events);
    assert!(seen.iter().any(|header| header.running));
    assert!(!seen.last().unwrap().running);
}

#[tokio::test]
async fn telegram_replies_offer_suggestions_that_send_their_text() {
    let harness = Harness::start().await;
    let full = "Ответ готов.\n[[suggest: Подробнее | Запустить снова => /run inbox]]";
    harness.runner.script(FakeReply::Events(vec![
        agent_host::Event::TextDelta {
            text: "Ответ готов.\n[".to_owned(),
        },
        agent_host::Event::TextDelta {
            text: "[suggest: Подробнее | Запустить снова => /run inbox]]".to_owned(),
        },
        agent_host::Event::Completed {
            text: full.to_owned(),
            usage: None,
        },
    ]));
    harness.api.push(json!({
        "update_id": 3000,
        "message": { "message_id": 77, "chat": { "id": OWNER, "type": "private" }, "from": { "id": OWNER }, "text": "что нового?" },
    }));
    harness
        .api
        .until(|api| !api.calls("editMessageReplyMarkup").is_empty())
        .await;
    let markup = harness.api.calls("editMessageReplyMarkup").remove(0);
    let buttons: Vec<(String, String)> = markup["reply_markup"]["inline_keyboard"][0]
        .as_array()
        .unwrap()
        .iter()
        .map(|button| {
            (
                button["text"].as_str().unwrap().to_owned(),
                button["callback_data"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        buttons,
        [
            ("Подробнее".to_owned(), "say:Подробнее".to_owned()),
            ("Запустить снова".to_owned(), "say:/run inbox".to_owned())
        ]
    );
    let reply_id = markup["message_id"].as_i64().unwrap();
    let shown: Vec<String> = harness
        .api
        .edits_of(reply_id)
        .iter()
        .filter_map(|edit| edit["text"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(shown.last().map(String::as_str), Some("Ответ готов."));
    let sent: Vec<String> = harness
        .api
        .calls("sendMessage")
        .iter()
        .filter_map(|body| body["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        shown
            .iter()
            .chain(&sent)
            .all(|text| !text.contains("[[") && !text.ends_with('['))
    );
    harness
        .runner
        .script(FakeReply::Text("Подробности.".to_owned()));
    harness.api.push(press("cb-1", reply_id, "say:Подробнее"));
    harness
        .api
        .until(|api| {
            api.calls("sendMessage")
                .iter()
                .chain(&api.calls("editMessageText"))
                .any(|body| body["text"] == "Подробности.")
        })
        .await;
    assert!(
        harness
            .runner
            .prompts()
            .iter()
            .any(|prompt| prompt.contains("Подробнее"))
    );
    harness
        .runner
        .script(FakeReply::Text(json!({ "items": [] }).to_string()));
    harness.api.push(press("cb-2", reply_id, "say:/run inbox"));
    harness
        .api
        .until(|api| {
            api.calls("sendMessage")
                .iter()
                .any(|body| body["text"] == "Запускаю наблюдение inbox.")
                && api
                    .calls("editMessageReplyMarkup")
                    .iter()
                    .any(|body| body["reply_markup"]["inline_keyboard"] == json!([]))
        })
        .await;
    let cleared = harness.api.calls("editMessageReplyMarkup");
    assert!(
        cleared
            .iter()
            .any(|body| body["reply_markup"]["inline_keyboard"] == json!([]))
    );
}

#[test]
fn suggestion_buttons_that_do_not_fit_telegram_callback_data_are_dropped() {
    use home_chat::suggestions::Suggestion;
    let long = "я".repeat(40);
    let keyboard = agent_host::telegram::suggestion_keyboard(&[
        Suggestion::new("ok", "ok"),
        Suggestion::new(long.clone(), long),
    ]);
    assert_eq!(keyboard[0].as_array().unwrap().len(), 1);
    assert_eq!(agent_host::telegram::suggestion_keyboard(&[]), json!([]));
}

#[test]
fn chat_channels_get_the_suggestion_rule_in_their_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let config = InstanceConfig::parse(
        &config_text(dir.path()),
        &std::fs::canonicalize(instance_dir()).unwrap(),
    )
    .unwrap();
    let prompts = agent_host::cli_stream::prepare_prompts(&config).unwrap();
    let app = std::fs::read_to_string(&prompts["app"]).unwrap();
    assert!(app.contains("[[suggest:"));
    let telegram = std::fs::read_to_string(&prompts["telegram"]).unwrap();
    assert!(telegram.contains("[[suggest:"));
}

#[tokio::test]
async fn the_app_routes_are_served_under_v1_chat() {
    let harness = Harness::start().await;
    let (status, _) = harness
        .get("/v1/chat/sessions/watch-inbox/commands", None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = harness
        .get("/v1/chat/sessions/watch-inbox/commands", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(names(&body), ["run", "sync", "new", "chats"]);
    let (status, body) = harness
        .get("/v1/chat/sessions/missing/commands", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "chat_session_not_found");
    let (status, header) = harness
        .get("/v1/chat/sessions/watch-inbox/header", Some(KEY))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header["header"]["actions"][0]["watchId"], "inbox");
    let (_, tracks) = harness
        .get("/v1/chat/sessions/tracks/header", Some(KEY))
        .await;
    assert_eq!(tracks["header"]["kind"], "tracks");
}

#[tokio::test]
async fn a_session_run_starts_only_the_watch_that_owns_the_session() {
    let harness = Harness::start().await;
    let (status, _) = harness
        .post("/v1/chat/sessions/watch-inbox/run", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for session in ["tracks", "inbox", "missing"] {
        let (status, body) = harness
            .post(&format!("/v1/chat/sessions/{session}/run"), Some(KEY), None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{session}");
        assert_eq!(body["error"]["code"], "watch_not_found", "{session}");
    }
    assert_eq!(harness.watches.statuses()[0].runs, 0);
    harness.runner.script(FakeReply::Hang);
    let (status, body) = harness
        .post("/v1/chat/sessions/watch-inbox/run", Some(KEY), None)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(body, json!({ "id": "inbox", "status": "started" }));
    let (status, busy) = harness
        .post("/v1/chat/sessions/watch-inbox/run", Some(KEY), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(busy["status"], "busy");
}
