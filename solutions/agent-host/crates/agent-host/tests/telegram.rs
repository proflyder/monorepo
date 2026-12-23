use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::fake::FakeRunner;
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::telegram::{
    ACTIVE_MARK, AUTH_CLI_ALERT_TEXT, AUTH_MCP_ALERT_TEXT, BotOptions, CHATS_TEXT,
    LOGIN_ANSWER_TEXT, LOGIN_DONE_TEXT, LOGIN_FAILED_TEXT, LOGIN_HINT_TEXT, LOGIN_STARTED_TEXT,
    LOGIN_TEXT, NEW_TEXT, SWITCHED_TEXT, TelegramBot, TelegramClient, VOICE_TEXT, fill,
    menu_commands,
};
use agent_host::{FailureKind, InstanceConfig, Runner};
use axum::Json;
use axum::extract::{Path, State};
use axum::routing::post;
use home_chat::Chat;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const OWNER: i64 = 4242;

#[derive(Default)]
struct FakeApi {
    updates: Mutex<VecDeque<Value>>,
    calls: Mutex<Vec<(String, Value)>>,
    next_message: Mutex<i64>,
    limited: AtomicBool,
    no_edits: AtomicBool,
    changed: tokio::sync::Notify,
}

impl FakeApi {
    fn push(&self, update: Value) {
        self.updates.lock().unwrap().push_back(update);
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

    fn texts(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "sendMessage" || name == "editMessageText")
            .filter_map(|(_, body)| body["text"].as_str().map(str::to_owned))
            .collect()
    }
}

async fn handle(
    State(api): State<Arc<FakeApi>>,
    Path((bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(bot, "botTEST-TOKEN");
    if method == "getUpdates" {
        let offset = body["offset"].as_i64().unwrap_or_default();
        let ready: Vec<Value> = {
            let mut queue = api.updates.lock().unwrap();
            let ready = queue
                .iter()
                .filter(|update| update["update_id"].as_i64().unwrap_or_default() >= offset)
                .cloned()
                .collect();
            queue.clear();
            ready
        };
        if ready.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return Json(json!({ "ok": true, "result": ready }));
    }
    if method == "sendMessage" && api.limited.swap(false, Ordering::SeqCst) {
        return Json(json!({
            "ok": false,
            "error_code": 429,
            "description": "Too Many Requests: retry after 1",
            "parameters": { "retry_after": 1 },
        }));
    }
    if method == "editMessageText" && api.no_edits.load(Ordering::SeqCst) {
        return Json(
            json!({ "ok": false, "error_code": 400, "description": "Bad Request: message can't be edited" }),
        );
    }
    let refused = method == "deleteMyCommands" && body["scope"]["type"] == "all_group_chats";
    api.calls.lock().unwrap().push((method.clone(), body));
    api.changed.notify_waiters();
    if refused {
        return Json(json!({ "ok": false, "error_code": 400, "description": "Bad Request" }));
    }
    let result = if method == "sendMessage" {
        let mut next = api.next_message.lock().unwrap();
        *next += 1;
        json!({ "message_id": *next })
    } else {
        json!(true)
    };
    Json(json!({ "ok": true, "result": result }))
}

struct Harness {
    api: Arc<FakeApi>,
    store: Arc<Store>,
    chat: Arc<Chat>,
    stop: CancellationToken,
    update: Mutex<i64>,
    login: Arc<agent_host::login::LoginState>,
}

impl Harness {
    async fn start() -> Self {
        Self::start_with(None).await
    }

    async fn start_with(login: Option<agent_host::login::LoginState>) -> Self {
        Self::start_full(None, login).await
    }

    async fn start_full(
        config_text: Option<String>,
        login: Option<agent_host::login::LoginState>,
    ) -> Self {
        let api = Arc::new(FakeApi::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new()
            .route("/{bot}/{method}", post(handle))
            .with_state(Arc::clone(&api));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let dir = std::env::var("INSTANCE_DIR").map_or_else(
            |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
            PathBuf::from,
        );
        let config = InstanceConfig::parse(
            config_text.as_deref().unwrap_or("instance: tg\nstate_dir: state\npersona_file: persona.md\nchannels:\n  telegram: { quote_context: true }\n  app: {}\n  voice: {}\nrunner:\n  kind: fake\napi:\n  listen: 127.0.0.1:0\n  key_env: UNUSED\n  completions_channel: voice\n  sessions_channel: app\nchat:\n  speaker: { title: Колонка }\n"),
            &std::fs::canonicalize(dir).unwrap(),
        )
        .unwrap();
        let config = Arc::new(config);
        let runner: Arc<dyn Runner> = FakeRunner::new();
        let store = Arc::new(Store::in_memory().unwrap());
        let mut host = Host::new(config, runner, Arc::clone(&store));
        if let Some(login) = login {
            host.login = Arc::new(login);
        }
        let host = Arc::new(host);
        let login = Arc::clone(&host.login);
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        let client = TelegramClient::new(&base, "TEST-TOKEN", None, Duration::ZERO).unwrap();
        let bot = TelegramBot::new(
            client,
            host,
            Arc::clone(&chat),
            BotOptions {
                owner: OWNER,
                channel: "telegram".to_owned(),
                commands: menu_commands(
                    &[("status".to_owned(), "Статус".to_owned())],
                    &[("report".to_owned(), "Отчёт".to_owned())],
                ),
                runner_commands: vec!["status".to_owned()],
                quote_context: true,
                poll_timeout: Duration::ZERO,
                edit_interval: Duration::ZERO,
            },
        );
        let stop = CancellationToken::new();
        tokio::spawn(bot.run(stop.clone()));
        Self {
            api,
            store,
            chat,
            stop,
            update: Mutex::new(0),
            login,
        }
    }

    fn message(&self, message: Value) {
        let id = {
            let mut id = self.update.lock().unwrap();
            *id += 1;
            *id
        };
        let mut update = json!({ "update_id": id });
        update["message"] = message;
        self.api.push(update);
    }

    fn owner_text(&self, text: &str) {
        let id = *self.update.lock().unwrap() + 100;
        self.message(json!({
            "message_id": id,
            "chat": { "id": OWNER, "type": "private" },
            "from": { "id": OWNER, "is_bot": false },
            "text": text,
        }));
    }

    fn choose(&self, session: &str) {
        let id = {
            let mut id = self.update.lock().unwrap();
            *id += 1;
            *id
        };
        self.api.push(json!({
            "update_id": id,
            "callback_query": {
                "id": format!("cb{id}"),
                "from": { "id": OWNER },
                "message": { "message_id": 1, "chat": { "id": OWNER, "type": "private" } },
                "data": format!("chat:{session}"),
            },
        }));
    }

    async fn wait_until(&self, what: &str, done: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what} never happened; seen {:?}", self.api.texts());
    }

    async fn signalled(&self, what: &str, done: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let changed = self.api.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if done() {
                return;
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                panic!("{what} never happened; seen {:?}", self.api.texts());
            }
        }
    }

    async fn wait_text(&self, expected: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if self.api.texts().iter().any(|text| text == expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no message {expected:?}; seen {:?}", self.api.texts());
    }

    async fn wait_message_session(&self, message: i64) -> String {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if let Some(session) = self.store.message_session(message).unwrap() {
                return session;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("message {message} is not linked to a session");
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn owner_messages_stream_into_an_edited_reply() {
    let harness = Harness::start().await;
    harness.owner_text("hello");
    harness.wait_text("new: hello").await;
    let sent = harness.api.calls("sendMessage");
    assert_eq!(sent[0]["text"], "…");
    assert_eq!(sent[0]["chat_id"], OWNER);
    assert!(sent[0]["reply_parameters"]["message_id"].as_i64().is_some());
    assert!(!harness.api.calls("editMessageText").is_empty());
    harness.owner_text("again");
    harness.wait_text("resumed: again").await;
    let offset = harness.store.setting("telegram.offset").unwrap();
    assert!(offset.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_are_ignored_and_groups_are_left() {
    let harness = Harness::start().await;
    harness.message(json!({ "message_id": 1, "chat": { "id": 7, "type": "private" }, "from": { "id": 7 }, "text": "hi" }));
    harness.message(json!({ "message_id": 2, "chat": { "id": OWNER, "type": "private" }, "from": { "id": 8 }, "text": "spoof" }));
    harness.message(json!({ "message_id": 3, "chat": { "id": -100, "type": "group" }, "from": { "id": OWNER }, "text": "group" }));
    harness.message(
        json!({ "message_id": 4, "chat": { "id": -200, "type": "channel" }, "text": "post" }),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while harness.api.calls("leaveChat").len() < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let left: Vec<i64> = harness
        .api
        .calls("leaveChat")
        .iter()
        .filter_map(|body| body["chat_id"].as_i64())
        .collect();
    assert_eq!(left, [-100, -200]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        harness.api.calls("sendMessage").is_empty(),
        "{:?}",
        harness.api.texts()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_is_refused_politely() {
    let harness = Harness::start().await;
    harness.message(json!({
        "message_id": 5,
        "chat": { "id": OWNER, "type": "private" },
        "from": { "id": OWNER },
        "voice": { "file_id": "x", "duration": 2 },
    }));
    harness.wait_text(VOICE_TEXT).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn new_starts_a_fresh_conversation() {
    let harness = Harness::start().await;
    harness.owner_text("first");
    harness.wait_text("new: first").await;
    harness.owner_text("/new");
    harness.wait_text(NEW_TEXT).await;
    harness.owner_text("second");
    harness.wait_text("new: second").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_the_answer_and_later_turns_wait_in_the_queue() {
    let harness = Harness::start().await;
    harness.owner_text("hold on");
    tokio::time::sleep(Duration::from_millis(200)).await;
    harness.owner_text("meanwhile");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !harness
            .api
            .texts()
            .iter()
            .any(|text| text.contains("meanwhile")),
        "{:?}",
        harness.api.texts()
    );
    harness.owner_text("/cancel");
    harness.wait_text(FailureKind::Cancelled.text()).await;
    harness
        .wait_until("the queued turn", || {
            harness
                .api
                .texts()
                .iter()
                .any(|text| text.ends_with(": meanwhile"))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_are_shared_with_the_app_and_switched_with_buttons() {
    let harness = Harness::start().await;
    harness.owner_text("from telegram");
    harness.wait_text("new: from telegram").await;
    let listed = harness.chat.sessions(false).unwrap().sessions;
    let from_telegram = listed
        .iter()
        .find(|session| {
            session
                .preview
                .as_ref()
                .is_some_and(|preview| preview.text == "new: from telegram")
        })
        .expect("telegram chat is visible to the app")
        .id
        .clone();
    assert_eq!(listed[0].id, "speaker");
    let from_app = harness
        .chat
        .create_session(&home_chat::model::CreateSession {
            title: Some("Из приложения".to_owned()),
        })
        .unwrap();
    harness.owner_text("/chats");
    harness
        .wait_until("the chat list", || {
            !harness
                .api
                .calls("sendMessage")
                .iter()
                .all(|body| body["text"] != CHATS_TEXT)
        })
        .await;
    let list = harness
        .api
        .calls("sendMessage")
        .into_iter()
        .find(|body| body["text"] == CHATS_TEXT)
        .unwrap();
    let buttons: Vec<(String, String)> = list["reply_markup"]["inline_keyboard"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row[0]["text"].as_str().unwrap().to_owned(),
                row[0]["callback_data"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        buttons[0],
        ("Колонка".to_owned(), "chat:speaker".to_owned())
    );
    assert!(buttons.contains(&("Из приложения".to_owned(), format!("chat:{}", from_app.id))));
    assert!(
        buttons
            .iter()
            .any(|(text, data)| text.starts_with(ACTIVE_MARK)
                && *data == format!("chat:{from_telegram}"))
    );
    harness.choose(&from_app.id);
    harness
        .wait_text(&format!("{SWITCHED_TEXT} Из приложения"))
        .await;
    assert_eq!(harness.api.calls("answerCallbackQuery").len(), 1);
    assert_eq!(
        harness
            .store
            .setting("telegram.active.4242")
            .unwrap()
            .as_deref(),
        Some(from_app.id.as_str())
    );
    harness.owner_text("continue here");
    harness.wait_text("new: continue here").await;
    let page = harness
        .chat
        .page_for(Some(&from_app.id), None, None, false)
        .unwrap();
    let texts: Vec<&str> = page
        .messages
        .iter()
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(texts, ["continue here", "new: continue here"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_created_with_new_is_visible_to_the_app_at_once() {
    let harness = Harness::start().await;
    let before = harness.chat.sessions(false).unwrap().sessions.len();
    harness.owner_text("/new");
    harness.wait_text(NEW_TEXT).await;
    let sessions = harness.chat.sessions(false).unwrap().sessions;
    assert_eq!(sessions.len(), before + 1);
    let active = harness
        .store
        .setting("telegram.active.4242")
        .unwrap()
        .unwrap();
    assert!(sessions.iter().any(|session| session.id == active));
}

#[tokio::test(flavor = "multi_thread")]
async fn long_replies_are_split_under_the_limit() {
    let harness = Harness::start().await;
    let long = "word ".repeat(800);
    harness.owner_text(long.trim());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while harness.api.calls("sendMessage").len() < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let texts = harness.api.texts();
    assert!(
        harness.api.calls("sendMessage").len() >= 2,
        "{}",
        texts.len()
    );
    assert!(texts.iter().all(|text| text.chars().count() <= 4000));
    let sent = harness.api.calls("sendMessage");
    assert!(sent[1]["reply_parameters"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn quoted_messages_reach_the_turn() {
    let harness = Harness::start().await;
    harness.message(json!({
        "message_id": 9,
        "chat": { "id": OWNER, "type": "private" },
        "from": { "id": OWNER },
        "text": "why?",
        "reply_to_message": { "text": "FIRING disk", "from": { "username": "alerts" } },
    }));
    harness
        .wait_text("new: [Reply to alerts: «FIRING disk»]\nwhy?")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owner_is_told_to_sign_in_when_login_is_required() {
    let missing = std::env::temp_dir().join("agent-host-telegram-no-credentials.json");
    let harness = Harness::start_with(Some(agent_host::login::LoginState::with_file(Some(
        missing,
    ))))
    .await;
    harness.owner_text("hello");
    harness.wait_text(LOGIN_TEXT).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !harness
            .api
            .texts()
            .iter()
            .any(|text| text.starts_with("new:"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_replaces_the_command_menu_and_survives_api_errors() {
    let harness = Harness::start().await;
    harness
        .wait_until("menu registered", || {
            harness.api.calls("setMyCommands").len() == 2
        })
        .await;
    let order: Vec<(String, String)> = harness
        .api
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| method.ends_with("MyCommands"))
        .map(|(method, body)| {
            (
                method.clone(),
                body["scope"]["type"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = [
        ("deleteMyCommands", "default"),
        ("deleteMyCommands", "all_private_chats"),
        ("deleteMyCommands", "all_group_chats"),
        ("setMyCommands", "default"),
        ("setMyCommands", "all_private_chats"),
    ]
    .iter()
    .map(|(method, scope)| ((*method).to_owned(), (*scope).to_owned()))
    .collect();
    assert_eq!(order, expected);
    let menu = harness.api.calls("setMyCommands");
    let names: Vec<&str> = menu[0]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["new", "chats", "cancel", "login", "status", "report"]
    );
    harness.owner_text("/new");
    harness.wait_text(NEW_TEXT).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn help_lists_every_command_of_the_menu() {
    let harness = Harness::start().await;
    harness.owner_text("/help");
    harness
        .wait_text(
            "Напишите сообщение, чтобы поговорить с ассистентом.\n\
             /new — Новый чат\n\
             /chats — Список чатов и выбор активного\n\
             /cancel — Остановить текущий ответ\n\
             /login — Вход CLI или MCP-сервера\n\
             /status — Статус\n\
             /report — Отчёт",
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_is_refreshed_while_the_turn_is_silent() {
    let harness = Harness::start().await;
    harness.owner_text("hold on");
    harness
        .wait_until("typing repeated", || {
            harness.api.calls("sendChatAction").len() >= 2
        })
        .await;
    harness.owner_text("/cancel");
}

#[tokio::test(flavor = "multi_thread")]
async fn runner_commands_reply_with_the_runner_text() {
    let harness = Harness::start().await;
    harness.owner_text("/status now");
    harness.wait_text("fake status: now").await;
    harness.owner_text("/unknown");
    harness.wait_text("new: /unknown").await;
}

fn login_config(state: &std::path::Path) -> String {
    let program = std::env::var("FAKE_LOGIN_CLI").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/fake-login-cli.sh"),
        PathBuf::from,
    );
    let program = std::fs::canonicalize(program).unwrap();
    format!(
        "instance: tg
state_dir: {state}
persona_file: persona.md
mcp_servers:
  home:
    url: http://127.0.0.1:9/mcp
  notes:
    url: http://127.0.0.1:9/notes
    login:
      args: [[\"mcp-login\"]]
channels:
  telegram: {{ quote_context: true }}
  app: {{}}
  voice: {{}}
runner:
  kind: cli-stream
  args:
    base: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  login:
    args: [[\"login\"]]
    credentials_file: {state}/cli/creds.json
  process:
    program: {program}
    env:
      HOME: {state}/home
      CLI_CONFIG: {state}/cli
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: voice
  sessions_channel: app
chat:
  speaker: {{ title: Колонка }}
",
        state = state.display(),
        program = program.display(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn login_command_relays_the_link_and_passes_the_code_to_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let harness = Harness::start_full(Some(login_config(&state)), None).await;
    harness.owner_text("/login");
    harness.wait_text(LOGIN_STARTED_TEXT).await;
    harness
        .wait_until("link relayed", || {
            harness.api.texts().iter().any(|text| {
                text.contains("https://login.example.test/device")
                    && text.contains("ABCD-1234")
                    && !text.contains('\u{1b}')
            })
        })
        .await;
    harness.owner_text("good-code");
    harness.wait_text(LOGIN_ANSWER_TEXT).await;
    harness.wait_text(LOGIN_DONE_TEXT).await;
    assert!(state.join("cli/creds.json").exists());
    assert_eq!(harness.login.status(), agent_host::login::LoginStatus::Ok);
    harness.owner_text("/login");
    harness
        .wait_until("second flow", || {
            harness
                .api
                .texts()
                .iter()
                .filter(|text| text.as_str() == LOGIN_STARTED_TEXT)
                .count()
                == 2
        })
        .await;
    harness.owner_text("bad-code");
    harness
        .wait_text(&fill(LOGIN_FAILED_TEXT, &[("instance", "tg")]))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn needs_auth_is_reported_to_the_owner_once() {
    let dir = tempfile::tempdir().unwrap();
    let state = std::fs::canonicalize(dir.path()).unwrap();
    let harness = Harness::start_full(Some(login_config(&state)), None).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..3 {
        harness.login.auth_failed();
        harness
            .login
            .mcp_status("home", agent_host::McpAuth::NeedsAuth);
        harness
            .login
            .mcp_status("notes", agent_host::McpAuth::NeedsAuth);
    }
    let home_hint = fill(LOGIN_HINT_TEXT, &[("target", "home"), ("instance", "tg")]);
    let notes_alert = fill(AUTH_MCP_ALERT_TEXT, &[("server", "notes")]);
    harness.wait_text(AUTH_CLI_ALERT_TEXT).await;
    harness.wait_text(&home_hint).await;
    harness.wait_text(&notes_alert).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let count = |expected: &str| {
        harness
            .api
            .texts()
            .iter()
            .filter(|text| text.as_str() == expected)
            .count()
    };
    assert_eq!(count(AUTH_CLI_ALERT_TEXT), 1);
    assert_eq!(count(&home_hint), 1);
    assert_eq!(count(&notes_alert), 1);
    harness
        .login
        .mcp_status("home", agent_host::McpAuth::Connected);
    harness
        .login
        .mcp_status("home", agent_host::McpAuth::NeedsAuth);
    harness
        .wait_until("re-armed alert", || count(&home_hint) == 2)
        .await;
    assert_eq!(
        harness.login.report()["mcp"]["notes"],
        serde_json::json!("needs_auth")
    );
}

const CHANNEL_HTML: &str = "💱 <b>Курсы валют на kurs.kz</b>\n\n🇺🇸 <b>USD → KZT</b>\n💵 Покупка: <code>487.20</code> ₸\n💸 Продажа: <code>485.50</code> ₸";

#[derive(Default)]
struct FakeMcp {
    calls: Mutex<Vec<Value>>,
    held: tokio::sync::Mutex<()>,
}

async fn mcp(
    State(fake): State<Arc<FakeMcp>>,
    Json(body): Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let method = body["method"].as_str().unwrap_or_default();
    match method {
        "initialize" => (
            [("mcp-session-id", "s1")],
            Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "fake", "version": "0"}}})),
        )
            .into_response(),
        "tools/call" => {
            fake.calls.lock().unwrap().push(body["params"].clone());
            drop(fake.held.lock().await);
            let tool = body["params"]["name"].as_str().unwrap_or_default();
            if tool == "broken" {
                return Json(json!({"jsonrpc": "2.0", "id": body["id"], "error": {"code": -32000, "message": "down"}})).into_response();
            }
            if tool == "currency_message" {
                return Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": {
                    "content": [{"type": "text", "text": "{}"}],
                    "structuredContent": {"speech": "plain", "details": {"html": CHANNEL_HTML}},
                }}))
                .into_response();
            }
            let display = format!("**USD/KZT** {tool} {}", body["params"]["arguments"]);
            Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": {
                "content": [{"type": "text", "text": "{}"}],
                "structuredContent": {"speech": "plain", "details": {"display": display}},
            }}))
            .into_response()
        }
        _ => axum::http::StatusCode::ACCEPTED.into_response(),
    }
}

async fn fake_mcp() -> (Arc<FakeMcp>, String) {
    let fake = Arc::new(FakeMcp::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = axum::Router::new()
        .route("/mcp", post(mcp))
        .with_state(Arc::clone(&fake));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (fake, url)
}

fn commands_config(url: &str) -> String {
    format!(
        "instance: tg\nstate_dir: state\npersona_file: persona.md\nmcp_servers:\n  infra: {{ url: \"{url}\" }}\ncommands:\n  - {{ name: rates, description: Курсы, server: infra, tool: currency_message, arg_tool: currency_history, arg: period }}\n  - {{ name: currency_check, description: Проверить, server: infra, tool: currency_check }}\n  - {{ name: broken, description: Сломано, server: infra, tool: broken }}\nchannels:\n  telegram: {{ quote_context: true }}\n  app: {{}}\n  voice: {{}}\nrunner:\n  kind: fake\napi:\n  listen: 127.0.0.1:0\n  key_env: UNUSED\n  completions_channel: voice\n  sessions_channel: app\nchat:\n  speaker: {{ title: Колонка }}\n"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn local_commands_call_the_tool_without_a_model_turn() {
    let (fake, url) = fake_mcp().await;
    let harness = Harness::start_full(Some(commands_config(&url)), None).await;
    for (index, command) in ["/rates", "/rates week", "/currency_check", "/broken"]
        .into_iter()
        .enumerate()
    {
        harness.owner_text(command);
        harness
            .signalled("a command reply", || {
                harness.api.calls("sendMessage").len() > index
            })
            .await;
    }
    let calls = fake.calls.lock().unwrap().clone();
    assert_eq!(
        calls[0],
        json!({"name": "currency_message", "arguments": {}})
    );
    assert_eq!(
        calls[1],
        json!({"name": "currency_history", "arguments": {"period": "week"}})
    );
    assert_eq!(calls[2], json!({"name": "currency_check", "arguments": {}}));
    let sent = harness.api.calls("sendMessage");
    assert_eq!(sent[0]["text"], CHANNEL_HTML);
    assert_eq!(sent[0]["parse_mode"], "HTML");
    assert_eq!(
        sent[1]["text"],
        "<b>USD/KZT</b> currency_history {&quot;period&quot;:&quot;week&quot;}"
    );
    assert_eq!(sent[3]["text"], "Команда не выполнена: сервис недоступен");
    assert!(
        harness
            .api
            .texts()
            .iter()
            .all(|text| !text.starts_with("new:"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn local_commands_are_in_the_menu_and_answer_in_the_app() {
    let (fake, url) = fake_mcp().await;
    let dir = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    let config =
        InstanceConfig::parse(&commands_config(&url), &std::fs::canonicalize(dir).unwrap())
            .unwrap();
    let menu = agent_host::local_commands::menu(&config);
    assert_eq!(menu[0], ("rates".to_owned(), "Курсы".to_owned()));
    let reply = agent_host::local_commands::run(&config, "/rates month").await;
    assert_eq!(
        reply.map(|reply| reply.plain()).as_deref(),
        Some("**USD/KZT** currency_history {\"period\":\"month\"}")
    );
    let reply = agent_host::local_commands::run(&config, "/rates").await;
    assert_eq!(
        reply,
        Some(agent_host::local_commands::LocalReply::Html(
            CHANNEL_HTML.to_owned()
        ))
    );
    assert_eq!(
        reply.map(|reply| reply.plain()).as_deref(),
        Some(
            "💱 Курсы валют на kurs.kz\n\n🇺🇸 USD → KZT\n💵 Покупка: 487.20 ₸\n💸 Продажа: 485.50 ₸"
        )
    );
    assert_eq!(
        agent_host::local_commands::run(&config, "/other").await,
        None
    );
    assert_eq!(
        agent_host::local_commands::run(&config, "rates").await,
        None
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_reply_arrives_after_the_wait() {
    let harness = Harness::start().await;
    harness.api.limited.store(true, Ordering::SeqCst);
    harness.owner_text("hello");
    harness.wait_text("new: hello").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_cannot_be_edited_in_is_sent_as_a_new_message() {
    let harness = Harness::start().await;
    harness.api.no_edits.store(true, Ordering::SeqCst);
    harness.owner_text("hello");
    harness.wait_text("new: hello").await;
    let sent = harness.api.calls("sendMessage");
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1]["text"], "new: hello");
    harness.wait_message_session(2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quoted_reply_continues_the_chat_of_the_quoted_message() {
    let harness = Harness::start().await;
    harness.owner_text("first");
    harness.wait_text("new: first").await;
    let session = harness.wait_message_session(1).await;
    harness.owner_text("/new");
    harness.wait_text(NEW_TEXT).await;
    harness.message(json!({
        "message_id": 300,
        "chat": { "id": OWNER, "type": "private" },
        "from": { "id": OWNER },
        "text": "and then?",
        "reply_to_message": { "message_id": 1, "chat": { "id": OWNER, "type": "private" }, "text": "new: first" },
    }));
    harness
        .wait_until("the quoted chat got the question", || {
            harness
                .chat
                .recent(&session, 10)
                .unwrap()
                .iter()
                .any(|message| message.text.contains("and then?"))
        })
        .await;
    harness.owner_text("second");
    harness.wait_text("new: second").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_command_does_not_hold_other_messages() {
    let (fake, url) = fake_mcp().await;
    let harness = Harness::start_full(Some(commands_config(&url)), None).await;
    let held = fake.held.lock().await;
    harness.owner_text("/currency_check");
    harness
        .wait_until("the command started", || {
            !fake.calls.lock().unwrap().is_empty()
        })
        .await;
    harness.owner_text("hello");
    harness.wait_text("new: hello").await;
    drop(held);
    harness
        .wait_until("the command answered", || {
            harness
                .api
                .texts()
                .iter()
                .any(|text| text.contains("USD/KZT"))
        })
        .await;
}
