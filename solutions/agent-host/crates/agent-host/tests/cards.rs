use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::api::{self, ApiState};
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::runner::{Event, FailureKind};
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient, TelegramDelivery};
use agent_host::tracks::{self, TrackStore, Tracks};
use agent_host::watch::{self, Watches, text};
use agent_host::{InstanceConfig, Runner};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::routing::post;
use home_chat::Chat;
use home_chat::model::{CardState, Message};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;

const OWNER: i64 = 4242;
const KEY: &str = "cards-test-key";
const SEND_PATTERN: &str = "mcp__account_chat__send_*";

fn instance_dir() -> PathBuf {
    std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    )
}

fn config_text(state_dir: &std::path::Path) -> String {
    format!(
        "instance: cards-test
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
}

impl FakeApi {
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
    }
}

async fn bot_api(
    State(api): State<Arc<FakeApi>>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if method == "getUpdates" {
        let ready: Vec<Value> = api.updates.lock().unwrap().drain(..).collect();
        if ready.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return Json(json!({ "ok": true, "result": ready }));
    }
    let result = if method == "sendMessage" {
        let mut next = api.next_message.lock().unwrap();
        *next += 1;
        json!({ "message_id": *next })
    } else {
        json!(true)
    };
    api.calls.lock().unwrap().push((method, body));
    Json(json!({ "ok": true, "result": result }))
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

fn tool_started() -> Event {
    Event::ToolStarted {
        id: "send".to_owned(),
        name: "mcp__account_chat__send_message".to_owned(),
    }
}

fn tool_completed(ok: bool) -> Event {
    Event::ToolCompleted {
        id: "send".to_owned(),
        name: "mcp__account_chat__send_message".to_owned(),
        ok,
    }
}

fn completed(text: &str) -> Event {
    Event::Completed {
        text: text.to_owned(),
        usage: None,
    }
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

fn reply_item(key: &str) -> Value {
    json!({
        "key": key,
        "title": format!("Item {key}"),
        "summary": "Someone asked **when**.",
        "verdict": "Needs an answer",
        "links": [{ "label": "Thread", "url": "https://chat.example.org/t/1" }],
        "status": "new",
        "reply": { "target": "thread 42", "label": "#support", "draft": "Tomorrow." },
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

    async fn deliver(&self, items: Value) {
        self.runner
            .script(FakeReply::Text(json!({ "items": items }).to_string()));
        self.watches.run_now("inbox").await.unwrap();
    }

    fn card_message(&self, session: &str, title: &str) -> Message {
        self.chat
            .recent(session, 50)
            .unwrap()
            .into_iter()
            .rev()
            .find(|message| {
                message
                    .card
                    .as_ref()
                    .is_some_and(|card| card.title == title)
            })
            .unwrap()
    }

    fn script_sent(&self) {
        self.runner.script(FakeReply::Events(vec![
            tool_started(),
            tool_completed(true),
            completed("sent"),
        ]));
    }

    fn current(&self, id: &str) -> Message {
        self.chat.message(id).unwrap()
    }

    fn telegram_of(&self, message: &Message) -> i64 {
        agent_host::cards::key_of(&self.host, &message.id).unwrap()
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

    async fn act(&self, message: &str, action: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.post(
            &format!("/api/chat/messages/{message}/actions/{action}"),
            Some(KEY),
            body,
        )
        .await
    }

    async fn wait_prompts(&self, count: usize) {
        eventually(|| self.runner.prompts().len() >= count).await;
    }

    async fn wait_channel(&self, channel: &str) {
        eventually(|| {
            self.runner
                .channels()
                .last()
                .is_some_and(|last| last == channel)
        })
        .await;
    }

    fn allows_send(&self, channel: &str) -> bool {
        let config = &self.host.config;
        let scopes = &config.channels[channel].write_scopes;
        config
            .write_tools
            .grants(scopes)
            .iter()
            .any(|tool| tool == SEND_PATTERN)
            && !config
                .write_tools
                .denied_in(scopes)
                .iter()
                .any(|tool| tool == SEND_PATTERN)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

fn keyboard_ids(body: &Value) -> Vec<String> {
    body["reply_markup"]["inline_keyboard"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| row.as_array().cloned().unwrap_or_default())
        .filter_map(|button| {
            button["callback_data"]
                .as_str()
                .map(|data| data.trim_start_matches("watch:").to_owned())
        })
        .collect()
}

fn ids(message: &Message) -> Vec<String> {
    message
        .card
        .as_ref()
        .map(|card| {
            card.actions
                .iter()
                .map(|action| action.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn state(message: &Message) -> (CardState, Option<String>) {
    let card = message.card.clone().unwrap();
    (card.state, card.state_note)
}

#[tokio::test]
async fn watch_cards_carry_the_shared_model_and_a_plain_fallback() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let message = harness.card_message("watch-inbox", "Item a");
    let card = message.card.clone().unwrap();
    assert_eq!(card.meta.as_deref(), Some("Needs an answer"));
    assert_eq!(card.body, "Someone asked **when**.");
    assert_eq!(card.links[0].url, "https://chat.example.org/t/1");
    let reply = card.reply.clone().unwrap();
    assert_eq!(
        (reply.label.as_str(), reply.draft.as_str()),
        ("#support", "Tomorrow.")
    );
    assert_eq!(
        ids(&message),
        [
            "draft",
            "explain",
            "reply-send",
            "reply-edit",
            "reply-skip",
            "to-track"
        ]
    );
    let send = card.action("reply-send").unwrap();
    assert_eq!(send.style, home_chat::model::ActionStyle::Primary);
    assert_eq!(send.confirm.as_deref(), Some(text::SEND_CONFIRM_TEXT));
    assert!(message.text.starts_with("**Item a**"));
    assert!(message.text.contains("_Tomorrow._"));
    let telegram = harness.api.calls("sendMessage");
    assert_eq!(keyboard_ids(&telegram[0]), ids(&message));
    assert_eq!(harness.telegram_of(&message), 1);
}

#[tokio::test]
async fn the_action_endpoint_checks_auth_card_and_action() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let uri = format!("/api/chat/messages/{}/actions/reply-skip", card.id);
    let (status, _) = harness.post(&uri, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = harness.post(&uri, Some("wrong"), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = harness.act(&card.id, "launch", None).await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("chat_action_unknown"))
    );
    let (status, body) = harness.act("m_missing", "reply-skip", None).await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("chat_not_found"))
    );
    let plain = harness.chat.post("watch-inbox", "no card here").unwrap();
    let (status, body) = harness.act(&plain.id, "reply-skip", None).await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("chat_card_not_found"))
    );
    let (status, body) = harness
        .act(&card.id, "reply-edit", Some(json!({ "text": "  " })))
        .await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::BAD_REQUEST, json!("chat_text_empty"))
    );
    let (status, body) = harness
        .act(
            &card.id,
            "reply-edit",
            Some(json!({ "text": "x", "future": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        harness.current(&card.id).version,
        body["version"].as_i64().unwrap()
    );
}

#[tokio::test]
async fn reply_send_from_the_app_runs_once_in_the_write_channel_and_updates_telegram() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let telegram = harness.telegram_of(&card);
    let before = harness.runner.prompts().len();
    harness.script_sent();
    let (status, body) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["card"]["stateNote"], text::SENDING_NOTE);
    assert_eq!(
        ids(&harness.current(&card.id)),
        ["draft", "explain", "to-track"]
    );
    harness.wait_prompts(before + 1).await;
    harness.wait_channel("watch-inbox.action.reply").await;
    assert!(harness.allows_send("watch-inbox.action.reply"));
    assert!(!harness.allows_send("watch-inbox"));
    let prompt = harness.runner.prompts().last().cloned().unwrap();
    assert!(prompt.contains("{\"target\":\"thread 42\",\"text\":\"Tomorrow.\"}"));
    eventually(|| {
        harness.api.edits_of(telegram).last().is_some_and(|edit| {
            keyboard_ids(edit) == ["draft", "explain", "to-track"]
                && edit["text"]
                    .as_str()
                    .is_some_and(|text| text.ends_with(&format!("<i>{}</i>", text::SENT_NOTE)))
        })
    })
    .await;

    let version = harness.current(&card.id).version;
    let (status, again) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        again["version"].as_i64(),
        Some(version),
        "a second press changes nothing"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(harness.runner.prompts().len(), before + 1, "no second send");

    harness
        .api
        .push(press("tg-send", telegram, "watch:reply-send"));
    eventually(|| !harness.api.calls("answerCallbackQuery").is_empty()).await;
    assert_eq!(
        harness.runner.prompts().len(),
        before + 1,
        "Telegram press is a no-op too"
    );
    assert_eq!(harness.current(&card.id).version, version);
}

fn drafted_item(key: &str, draft: &str) -> Value {
    let mut item = reply_item(key);
    item["reply"]["draft"] = json!(draft);
    item
}

fn session_message(session: &str, client_id: &str, text: &str) -> home_chat::model::SendRequest {
    home_chat::model::SendRequest {
        client_id: client_id.to_owned(),
        session_id: Some(session.to_owned()),
        text: text.to_owned(),
        reply_to: None,
        attachments: Vec::new(),
    }
}

#[tokio::test]
async fn queued_sends_keep_their_own_draft_and_channel() {
    let harness = Harness::start().await;
    harness
        .deliver(json!([
            drafted_item("a", "First draft."),
            drafted_item("b", "Second draft."),
        ]))
        .await;
    let first = harness.card_message("watch-inbox", "Item a");
    let second = harness.card_message("watch-inbox", "Item b");
    let before = harness.runner.prompts().len();
    let running = harness
        .chat
        .send(&session_message("watch-inbox", "c-hold", "hold"))
        .unwrap();
    harness.wait_prompts(before + 1).await;
    harness
        .chat
        .send(&session_message(
            "watch-inbox",
            "c-ask",
            "ordinary question",
        ))
        .unwrap();
    harness.act(&first.id, "reply-send", None).await;
    harness.api.push(press(
        "tg-send",
        harness.telegram_of(&second),
        "watch:reply-send",
    ));
    eventually(|| harness.chat.running_in("watch-inbox").len() == 4).await;
    harness.runner.script(FakeReply::Text("answer".to_owned()));
    harness.script_sent();
    harness.script_sent();
    harness.chat.stop(&running.reply.id).unwrap();
    harness.wait_prompts(before + 4).await;

    assert_eq!(
        harness.runner.channels()[before + 1..],
        [
            "watch-inbox",
            "watch-inbox.action.reply",
            "watch-inbox.action.reply"
        ]
    );
    let prompts = harness.runner.prompts()[before + 1..].to_vec();
    assert!(prompts[0].ends_with("ordinary question"));
    assert!(prompts[1].contains("\"text\":\"First draft.\""));
    assert!(prompts[2].contains("\"text\":\"Second draft.\""));
    for card in [&first, &second] {
        eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SENT_NOTE))
            .await;
    }
}

#[tokio::test]
async fn retrying_a_failed_send_message_keeps_its_draft_and_channel() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let before = harness.runner.prompts().len();
    harness
        .runner
        .script(FakeReply::FailBeforeInit("overloaded".to_owned()));
    harness.act(&card.id, "reply-send", None).await;
    eventually(|| ids(&harness.current(&card.id)).contains(&"reply-send".to_owned())).await;
    let failed = harness
        .chat
        .recent("watch-inbox", 50)
        .unwrap()
        .into_iter()
        .rev()
        .find(|message| message.status == home_chat::model::Status::Failed)
        .unwrap();
    harness.script_sent();
    harness.chat.retry(&failed.id).unwrap();
    harness.wait_prompts(before + 2).await;
    harness.wait_channel("watch-inbox.action.reply").await;
    assert!(
        harness
            .runner
            .prompts()
            .last()
            .unwrap()
            .contains("\"text\":\"Tomorrow.\"")
    );
}

#[tokio::test]
async fn reply_send_from_telegram_is_reflected_in_the_app() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let before = harness.runner.prompts().len();
    harness.script_sent();
    harness.api.push(press(
        "tg-send",
        harness.telegram_of(&card),
        "watch:reply-send",
    ));
    harness.wait_prompts(before + 1).await;
    harness.wait_channel("watch-inbox.action.reply").await;
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SENT_NOTE)).await;
    let current = harness.current(&card.id);
    assert_eq!(ids(&current), ["draft", "explain", "to-track"]);
    let (_, again) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(again["version"].as_i64(), Some(current.version));
}

#[tokio::test]
async fn reply_skip_syncs_both_ways() {
    let harness = Harness::start().await;
    harness
        .deliver(json!([reply_item("a"), reply_item("b")]))
        .await;
    let first = harness.card_message("watch-inbox", "Item a");
    let (_, body) = harness.act(&first.id, "reply-skip", None).await;
    assert_eq!(body["card"]["stateNote"], text::SKIPPED_TEXT);
    let edit = harness
        .api
        .edits_of(harness.telegram_of(&first))
        .last()
        .cloned()
        .unwrap();
    assert_eq!(keyboard_ids(&edit), ["draft", "explain", "to-track"]);

    let second = harness.card_message("watch-inbox", "Item b");
    harness.api.push(press(
        "tg-skip",
        harness.telegram_of(&second),
        "watch:reply-skip",
    ));
    eventually(|| harness.current(&second.id).version > second.version).await;
    let current = harness.current(&second.id);
    assert_eq!(
        state(&current),
        (CardState::Open, Some(text::SKIPPED_TEXT.to_owned()))
    );
    assert_eq!(ids(&current), ["draft", "explain", "to-track"]);
    assert_eq!(
        harness.runner.prompts().len(),
        1,
        "skips never run the model"
    );
}

#[tokio::test]
async fn reply_edit_from_the_app_replaces_the_draft_on_both_surfaces() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let telegram = harness.telegram_of(&card);
    let (status, untouched) = harness.act(&card.id, "reply-edit", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        untouched["version"].as_i64(),
        Some(card.version),
        "edit without text only opens the composer"
    );
    let (status, body) = harness
        .act(
            &card.id,
            "reply-edit",
            Some(json!({ "text": "On Monday." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["card"]["stateNote"], text::DRAFT_UPDATED_MARK);
    assert_eq!(
        ids(&harness.current(&card.id)),
        ["draft", "explain", "to-track"]
    );
    let fresh = harness.card_message("watch-inbox", "Item a");
    assert_ne!(fresh.id, card.id);
    assert_eq!(
        fresh.card.as_ref().unwrap().reply.as_ref().unwrap().draft,
        "On Monday."
    );
    assert!(ids(&fresh).contains(&"reply-send".to_owned()));
    let resent = harness.api.calls("sendMessage").last().cloned().unwrap();
    assert_eq!(resent["reply_parameters"]["message_id"], telegram);
    assert!(
        resent["text"]
            .as_str()
            .unwrap()
            .ends_with("<i>On Monday.</i>")
    );
    assert_eq!(
        keyboard_ids(&harness.api.edits_of(telegram).last().cloned().unwrap()),
        ["draft", "explain", "to-track"]
    );
    assert_eq!(
        harness.runner.prompts().len(),
        1,
        "edits never run the model"
    );

    let before = harness.runner.prompts().len();
    harness.script_sent();
    let (_, sent) = harness.act(&fresh.id, "reply-send", None).await;
    assert_eq!(sent["card"]["stateNote"], text::SENDING_NOTE);
    harness.wait_prompts(before + 1).await;
    assert!(
        harness
            .runner
            .prompts()
            .last()
            .unwrap()
            .contains("\"text\":\"On Monday.\"")
    );
}

#[tokio::test]
async fn reply_edit_from_telegram_marks_the_old_card_in_the_app() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let telegram = harness.telegram_of(&card);
    harness
        .api
        .push(press("tg-edit", telegram, "watch:reply-edit"));
    eventually(|| {
        harness
            .api
            .calls("sendMessage")
            .iter()
            .any(|body| body["text"] == text::EDIT_PROMPT_TEXT)
    })
    .await;
    harness.api.push(json!({
        "update_id": 2000,
        "message": {
            "message_id": 900,
            "chat": { "id": OWNER, "type": "private" },
            "from": { "id": OWNER, "is_bot": false },
            "text": "Next week.",
            "reply_to_message": { "message_id": telegram, "text": "card" },
        },
    }));
    eventually(|| harness.current(&card.id).version > card.version).await;
    assert_eq!(
        state(&harness.current(&card.id)),
        (CardState::Open, Some(text::DRAFT_UPDATED_MARK.to_owned()))
    );
    let fresh = harness.card_message("watch-inbox", "Item a");
    assert_eq!(fresh.card.unwrap().reply.unwrap().draft, "Next week.");
}

#[tokio::test]
async fn custom_watch_actions_run_turns_from_either_surface() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let telegram = harness.telegram_of(&card);
    let before = harness.runner.prompts().len();
    let (_, body) = harness.act(&card.id, "explain", None).await;
    let started = watch::fill(text::ACTION_STARTED_TEXT, &[("label", "Explain")]);
    assert_eq!(body["card"]["stateNote"], started);
    assert_eq!(body["card"]["state"], "open");
    harness.wait_prompts(before + 1).await;
    harness.wait_channel("watch-inbox").await;
    assert!(
        harness
            .runner
            .prompts()
            .last()
            .unwrap()
            .contains("Explain this item")
    );
    assert!(!harness.allows_send("watch-inbox"));
    let edit = harness.api.edits_of(telegram).last().cloned().unwrap();
    assert!(
        edit["text"]
            .as_str()
            .unwrap()
            .ends_with(&format!("<i>{started}</i>"))
    );
    assert_eq!(keyboard_ids(&edit), ids(&card));

    harness.api.push(press("tg-draft", telegram, "watch:draft"));
    harness.wait_prompts(before + 2).await;
    assert!(
        harness
            .runner
            .prompts()
            .last()
            .unwrap()
            .contains(text::CONFIRM_RULE)
    );
    let drafted = watch::fill(text::ACTION_STARTED_TEXT, &[("label", "Draft a reply")]);
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(drafted.as_str())).await;
}

#[tokio::test]
async fn to_track_from_either_surface_creates_one_track_and_hides_the_button() {
    let harness = Harness::start().await;
    harness
        .deliver(json!([reply_item("a"), reply_item("b")]))
        .await;
    let first = harness.card_message("watch-inbox", "Item a");
    let (_, body) = harness.act(&first.id, "to-track", None).await;
    assert!(
        body["card"]["stateNote"]
            .as_str()
            .unwrap()
            .starts_with("Трек ")
    );
    assert!(!ids(&harness.current(&first.id)).contains(&"to-track".to_owned()));
    assert_eq!(harness.tracks.store.list(false).unwrap().len(), 1);
    let track_card = harness.card_message(tracks::SESSION, "Item a");
    assert!(ids(&track_card).contains(&tracks::CLOSE_ACTION.to_owned()));
    let (_, again) = harness.act(&first.id, "to-track", None).await;
    assert_eq!(again["version"], body["version"]);
    assert_eq!(harness.tracks.store.list(false).unwrap().len(), 1);

    let second = harness.card_message("watch-inbox", "Item b");
    harness.api.push(press(
        "tg-track",
        harness.telegram_of(&second),
        "watch:to-track",
    ));
    eventually(|| harness.tracks.store.list(false).unwrap().len() == 2).await;
    eventually(|| !ids(&harness.current(&second.id)).contains(&"to-track".to_owned())).await;
}

async fn track_card(harness: &Harness) -> Message {
    harness
        .tracks
        .call_tool(
            "track_upsert",
            &json!({ "title": "Vendor question", "next_step": "Ask legal", "reply": { "target": "vendor thread", "label": "#vendor", "draft": "We agree." } }),
        )
        .await
        .unwrap();
    harness.tracks.sync().await;
    harness.card_message(tracks::SESSION, "Vendor question")
}

async fn propose_card(harness: &Harness) -> Message {
    harness
        .tracks
        .call_tool(
            "track_upsert",
            &json!({ "title": "Vendor follow-up", "reply": { "target": "vendor thread", "draft": "We agree." } }),
        )
        .await
        .unwrap();
    let track = harness.tracks.store.list(false).unwrap().pop().unwrap();
    harness
        .tracks
        .store
        .set_reply_state(&track.id, tracks::ReplyState::Skipped, 1)
        .unwrap();
    harness.tracks.sync().await;
    harness.card_message(tracks::SESSION, "Vendor follow-up")
}

#[tokio::test]
async fn old_track_next_button_is_an_unknown_action() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    let before = harness.runner.prompts().len();
    let (status, _) = harness.act(&card.id, "track-next", None).await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(harness.runner.prompts().len(), before);
}

#[tokio::test]
async fn track_cards_with_an_open_draft_carry_reply_buttons_and_the_reply_block() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    assert_eq!(
        ids(&card),
        [
            "reply-send",
            "reply-edit",
            "reply-skip",
            tracks::REFRESH_ACTION,
            tracks::CLOSE_ACTION
        ]
    );
    let view = card.card.unwrap();
    assert_eq!(view.body, "**Дальше:** Ask legal");
    assert!(view.meta.unwrap().starts_with("Ждут меня"));
    assert_eq!(view.reply.unwrap().draft, "We agree.");
    let close = view
        .actions
        .iter()
        .find(|action| action.id == tracks::CLOSE_ACTION)
        .unwrap();
    assert_eq!(close.style, home_chat::model::ActionStyle::Danger);
    assert!(close.confirm.is_some());
}

#[tokio::test]
async fn track_turn_buttons_run_in_the_tracks_channel_from_either_surface() {
    let harness = Harness::start().await;
    let card = propose_card(&harness).await;
    assert_eq!(
        ids(&card),
        [
            tracks::REFRESH_ACTION,
            tracks::CLOSE_ACTION,
            tracks::PROPOSE_ACTION
        ]
    );
    let telegram = harness.telegram_of(&card);
    let mut expected = harness.runner.prompts().len();
    for (action, label, prompt) in [
        (
            tracks::REFRESH_ACTION,
            tracks::text::REFRESH_LABEL,
            tracks::text::REFRESH_PROMPT,
        ),
        (
            tracks::PROPOSE_ACTION,
            tracks::text::PROPOSE_LABEL,
            tracks::text::PROPOSE_PROMPT,
        ),
    ] {
        let (_, body) = harness.act(&card.id, action, None).await;
        let started = watch::fill(text::ACTION_STARTED_TEXT, &[("label", label)]);
        assert_eq!(body["card"]["stateNote"], started, "{action}");
        expected += 1;
        harness.wait_prompts(expected).await;
        harness.wait_channel(tracks::CHANNEL).await;
        assert!(harness.runner.prompts().last().unwrap().starts_with(prompt));
        let edit = harness.api.edits_of(telegram).last().cloned().unwrap();
        assert!(
            edit["text"]
                .as_str()
                .unwrap()
                .ends_with(&format!("<i>{started}</i>"))
        );

        harness.api.push(press(
            &format!("tg-{action}"),
            telegram,
            &format!("watch:{action}"),
        ));
        expected += 1;
        harness.wait_prompts(expected).await;
        assert!(harness.runner.prompts().last().unwrap().starts_with(prompt));
    }
    assert!(!harness.allows_send(tracks::CHANNEL));
}

#[tokio::test]
async fn track_close_from_the_app_finishes_the_card_everywhere() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    let (_, body) = harness.act(&card.id, tracks::CLOSE_ACTION, None).await;
    assert_eq!(body["card"]["state"], "done");
    assert!(harness.tracks.store.list(false).unwrap().is_empty());
    let edit = harness
        .api
        .edits_of(harness.telegram_of(&card))
        .last()
        .cloned()
        .unwrap();
    assert!(keyboard_ids(&edit).is_empty());
    let (_, again) = harness.act(&card.id, tracks::REFRESH_ACTION, None).await;
    assert_eq!(
        again["version"], body["version"],
        "a done card ignores presses"
    );
}

#[tokio::test]
async fn track_close_from_telegram_finishes_the_app_card() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    harness.api.push(press(
        "tg-close",
        harness.telegram_of(&card),
        "watch:track-close",
    ));
    eventually(|| state(&harness.current(&card.id)).0 == CardState::Done).await;
    assert!(harness.tracks.store.list(false).unwrap().is_empty());
}

#[tokio::test]
async fn track_replies_send_skip_and_edit_sync_both_ways() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    let before = harness.runner.prompts().len();
    let (_, edited) = harness
        .act(
            &card.id,
            "reply-edit",
            Some(json!({ "text": "We agree, with notes." })),
        )
        .await;
    assert_eq!(edited["card"]["stateNote"], text::DRAFT_UPDATED_MARK);
    let fresh = harness.card_message(tracks::SESSION, "Vendor question");
    assert_ne!(fresh.id, card.id);
    assert_eq!(
        fresh.card.as_ref().unwrap().reply.as_ref().unwrap().draft,
        "We agree, with notes."
    );

    harness.script_sent();
    harness.api.push(press(
        "tg-send",
        harness.telegram_of(&fresh),
        "watch:reply-send",
    ));
    harness.wait_prompts(before + 1).await;
    harness.wait_channel(tracks::REPLY_CHANNEL).await;
    assert!(harness.allows_send(tracks::REPLY_CHANNEL));
    eventually(|| !ids(&harness.current(&fresh.id)).contains(&"reply-send".to_owned())).await;
    eventually(|| state(&harness.current(&fresh.id)).1.as_deref() == Some(text::SENT_NOTE)).await;
    let (_, again) = harness.act(&fresh.id, "reply-send", None).await;
    assert_eq!(again["card"]["stateNote"], text::SENT_NOTE);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(harness.runner.prompts().len(), before + 1);

    harness
        .tracks
        .call_tool(
            "track_upsert",
            &json!({ "title": "Second", "reply": { "target": "t2", "draft": "Fine." } }),
        )
        .await
        .unwrap();
    harness.tracks.sync().await;
    let second = harness.card_message(tracks::SESSION, "Second");
    let (_, skipped) = harness.act(&second.id, "reply-skip", None).await;
    assert_eq!(skipped["card"]["stateNote"], text::SKIPPED_TEXT);
    let edit = harness
        .api
        .edits_of(harness.telegram_of(&second))
        .last()
        .cloned()
        .unwrap();
    assert!(!keyboard_ids(&edit).contains(&"reply-send".to_owned()));
}

#[tokio::test]
async fn cards_whose_source_is_gone_expire_and_stay_expired() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    harness
        .tracks
        .store
        .close(&harness.tracks.store.list(false).unwrap()[0].id, None, 1)
        .unwrap();
    harness.script_sent();
    let (_, body) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(
        body["card"]["stateNote"],
        text::SENDING_NOTE,
        "a closed track still holds its proposed reply"
    );
    let unknown = harness
        .chat
        .post_card(
            tracks::SESSION,
            "orphan",
            &card.card.clone().unwrap(),
            false,
        )
        .unwrap();
    agent_host::cards::link(&harness.host, -999, &unknown.id);
    let (status, expired) = harness.act(&unknown.id, tracks::REFRESH_ACTION, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(expired["card"]["state"], "expired");
    assert_eq!(expired["card"]["stateNote"], text::ACTION_GONE_TEXT);
    let (status, again) = harness.act(&unknown.id, tracks::REFRESH_ACTION, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["version"], expired["version"]);
}

#[tokio::test]
async fn stale_and_done_watch_items_settle_their_original_cards() {
    let harness = Harness::start().await;
    let mut pending = reply_item("p");
    pending["status"] = json!("pending");
    harness.deliver(json!([pending.clone()])).await;
    let card = harness.card_message("watch-inbox", "Item p");
    pending["status"] = json!("done");
    harness.deliver(json!([pending])).await;
    let current = harness.current(&card.id);
    assert_eq!(
        state(&current),
        (CardState::Done, Some(text::DONE_MARK.to_owned()))
    );
    let edit = harness
        .api
        .edits_of(harness.telegram_of(&card))
        .last()
        .cloned()
        .unwrap();
    assert!(keyboard_ids(&edit).is_empty());
}

#[tokio::test]
async fn a_failed_send_brings_back_send_and_edit_and_keeps_other_actions() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let telegram = harness.telegram_of(&card);
    harness
        .runner
        .script(FakeReply::Text("error: channel is archived".to_owned()));
    let (_, sending) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(sending["card"]["stateNote"], text::SENDING_NOTE);
    let failed = watch::fill(
        text::SEND_FAILED_NOTE,
        &[("reason", "error: channel is archived")],
    );
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(failed.as_str())).await;
    let current = harness.current(&card.id);
    assert_eq!(state(&current).0, CardState::Open);
    assert_eq!(
        ids(&current),
        ["draft", "explain", "reply-send", "reply-edit", "to-track"]
    );
    eventually(|| {
        harness
            .api
            .edits_of(telegram)
            .last()
            .is_some_and(|edit| keyboard_ids(edit).contains(&"reply-send".to_owned()))
    })
    .await;
    let before = harness.runner.prompts().len();
    harness.script_sent();
    let (_, retried) = harness.act(&card.id, "reply-send", None).await;
    assert_eq!(retried["card"]["stateNote"], text::SENDING_NOTE);
    harness.wait_prompts(before + 1).await;
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SENT_NOTE)).await;
    assert_eq!(
        ids(&harness.current(&card.id)),
        ["draft", "explain", "to-track"]
    );
}

#[tokio::test]
async fn a_failed_track_send_reopens_the_track_reply() {
    let harness = Harness::start().await;
    let card = track_card(&harness).await;
    harness
        .runner
        .script(FakeReply::Text("could not post".to_owned()));
    harness.api.push(press(
        "tg-send",
        harness.telegram_of(&card),
        "watch:reply-send",
    ));
    let failed = watch::fill(text::SEND_FAILED_NOTE, &[("reason", "could not post")]);
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(failed.as_str())).await;
    assert!(
        harness.tracks.store.list(false).unwrap()[0]
            .open_reply()
            .is_some()
    );
    assert!(ids(&harness.current(&card.id)).contains(&"reply-edit".to_owned()));
}

#[tokio::test]
async fn a_completed_send_tool_counts_as_sent_whatever_the_answer_says() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    harness.runner.script(FakeReply::Events(vec![
        tool_started(),
        tool_completed(true),
        completed("**Сообщение отправлено**"),
    ]));
    harness.act(&card.id, "reply-send", None).await;
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SENT_NOTE)).await;
    assert!(!ids(&harness.current(&card.id)).contains(&"reply-send".to_owned()));
}

#[tokio::test]
async fn a_send_cut_after_the_tool_started_is_unknown_and_stays_closed() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    harness.runner.script(FakeReply::Events(vec![
        tool_started(),
        Event::failed(FailureKind::Timeout, "turn timed out"),
    ]));
    harness.act(&card.id, "reply-send", None).await;
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SEND_UNKNOWN_NOTE))
        .await;
    assert!(!ids(&harness.current(&card.id)).contains(&"reply-send".to_owned()));
}

#[tokio::test]
async fn a_send_that_the_tool_refused_can_be_repeated() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    harness.runner.script(FakeReply::Events(vec![
        tool_started(),
        tool_completed(false),
        completed("sent"),
    ]));
    harness.act(&card.id, "reply-send", None).await;
    eventually(|| ids(&harness.current(&card.id)).contains(&"reply-send".to_owned())).await;
}

#[tokio::test]
async fn a_send_cut_by_a_restart_is_settled_at_start() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let reply = harness.card_message("watch-inbox", "Item a").id;
    let key = harness.telegram_of(&card);
    let setting = format!("card.sending.{reply}");
    harness
        .host
        .store
        .set_setting(&setting, &key.to_string())
        .unwrap();
    agent_host::cards::Actions::new(Arc::clone(&harness.host), Arc::clone(&harness.chat))
        .resume_sends();
    eventually(|| state(&harness.current(&card.id)).1.as_deref() == Some(text::SEND_UNKNOWN_NOTE))
        .await;
    eventually(|| harness.host.store.setting(&setting).unwrap().is_none()).await;
}

#[tokio::test]
async fn card_actions_are_served_under_v1_chat_and_hide_alerts() {
    let harness = Harness::start().await;
    harness.deliver(json!([reply_item("a")])).await;
    let card = harness.card_message("watch-inbox", "Item a");
    let uri = format!("/v1/chat/messages/{}/actions/reply-skip", card.id);
    let (status, _) = harness.post(&uri, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = harness.post(&uri, Some(KEY), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], json!(card.id));
    let webhook: home_chat::alerts::Webhook = serde_json::from_value(json!({
        "alerts": [{
            "status": "firing",
            "labels": { "alertname": "PodCrashLooping", "severity": "critical" },
            "annotations": { "summary": "restarting" },
            "startsAt": "2026-11-20T08:00:00Z",
            "fingerprint": "f00dfeed"
        }]
    }))
    .unwrap();
    assert_eq!(harness.chat.ingest(&webhook), 1);
    let alert = harness
        .chat
        .page_for(None, None, Some(50), true)
        .unwrap()
        .messages
        .into_iter()
        .find(|message| message.alert.is_some())
        .unwrap();
    let alert_uri = format!("/v1/chat/messages/{}/actions/reply-skip", alert.id);
    let (status, body) = harness.post(&alert_uri, Some(KEY), None).await;
    assert_eq!(
        (status, body["code"].clone()),
        (StatusCode::NOT_FOUND, json!("chat_card_not_found"))
    );
    let request = Request::builder()
        .method("POST")
        .uri(&alert_uri)
        .header("authorization", format!("Bearer {KEY}"))
        .header(home_chat::ALERTS_HIDDEN_HEADER, "1")
        .body(Body::empty())
        .unwrap();
    let response = harness.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["code"], "chat_not_found");
}

#[tokio::test]
async fn owner_changes_made_during_a_run_survive_it() {
    let harness = Harness::start().await;
    harness
        .deliver(json!([
            reply_item("skipped"),
            reply_item("edited"),
            reply_item("asked")
        ]))
        .await;
    let skipped = harness.card_message("watch-inbox", "Item skipped");
    let edited = harness.card_message("watch-inbox", "Item edited");
    let asked = harness.telegram_of(&harness.card_message("watch-inbox", "Item asked"));
    let gate = Arc::new(tokio::sync::Notify::new());
    harness.runner.script(FakeReply::After(
        Arc::clone(&gate),
        json!({ "items": [reply_item("fresh")] }).to_string(),
    ));
    let prompts = harness.runner.prompts().len();
    let watches = Arc::clone(&harness.watches);
    let run = tokio::spawn(async move { watches.run_now("inbox").await });
    harness.wait_prompts(prompts + 1).await;

    harness.act(&skipped.id, "reply-skip", None).await;
    let (status, _) = harness
        .act(
            &edited.id,
            "reply-edit",
            Some(json!({ "text": "Next week." })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    harness.api.push(press("ask", asked, "watch:reply-edit"));
    eventually(|| !harness.watches.state("inbox").edits.is_empty()).await;
    gate.notify_one();
    run.await.unwrap().unwrap();

    let after = harness.watches.state("inbox");
    assert!(after.closed_replies.contains("skipped"));
    assert_eq!(
        after.items["edited"].reply.clone().unwrap().draft,
        "Next week."
    );
    assert!(!after.edits.is_empty());
    assert!(after.items.contains_key("fresh"));
}

#[tokio::test]
async fn buttons_on_a_follow_up_card_run_its_item() {
    let harness = Harness::start().await;
    let mut item = reply_item("p");
    item["status"] = json!("pending");
    harness.deliver(json!([item.clone()])).await;
    let first = harness.telegram_of(&harness.card_message("watch-inbox", "Item p"));
    item["status"] = json!("done");
    harness.deliver(json!([item])).await;
    let done = harness.telegram_of(&harness.card_message("watch-inbox", "Item p"));
    assert_ne!(first, done);
    assert!(harness.watches.card(done).is_some());
    let prompts = harness.runner.prompts().len();
    harness.api.push(press("p1", done, "watch:explain"));
    harness.wait_prompts(prompts + 1).await;
    assert!(
        harness.runner.prompts()[prompts].contains("Explain this item in two sentences."),
        "{:?}",
        harness.runner.prompts()
    );
}

#[tokio::test]
async fn a_summary_button_answers_in_the_session_of_the_watch() {
    let harness = Harness::start().await;
    harness.runner.script(FakeReply::Text(
        json!({ "items": [reply_item("a")] }).to_string(),
    ));
    harness.api.push(json!({
        "update_id": 1001,
        "message": {
            "message_id": 900,
            "chat": { "id": OWNER, "type": "private" },
            "from": { "id": OWNER },
            "text": "/run inbox",
        },
    }));
    let summary = || {
        harness.api.calls("sendMessage").iter().position(|body| {
            body["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
                .as_str()
                .is_some_and(|data| !data.starts_with("watch:"))
        })
    };
    eventually(|| summary().is_some()).await;
    let index = summary().unwrap();
    let data =
        harness.api.calls("sendMessage")[index]["reply_markup"]["inline_keyboard"][0][0]
            ["callback_data"]
            .as_str()
            .unwrap()
            .to_owned();
    let message = i64::try_from(index).unwrap() + 1;
    eventually(|| {
        harness
            .host
            .store
            .message_session(message)
            .unwrap()
            .is_some()
    })
    .await;
    let prompts = harness.runner.prompts().len();
    harness.api.push(press("s1", message, &data));
    harness.wait_prompts(prompts + 1).await;
    assert_eq!(harness.runner.channels().last().unwrap(), "watch-inbox");
}
