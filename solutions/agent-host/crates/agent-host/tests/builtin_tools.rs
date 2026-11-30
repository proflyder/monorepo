use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_host::api::{ApiState, router};
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::telegram::{BotOptions, TelegramBot, TelegramClient};
use agent_host::watch::{Watches, mcp, text};
use agent_host::{InstanceConfig, Runner};
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::routing::post;
use home_chat::Chat;
use home_chat::model::{Role, SendRequest, Status};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const KEY: &str = "test-key";
const TOOL_TOKEN: &str = "watch-tool-token";
const OWNER: i64 = 4242;
const DIGEST_TITLE: &str = "IT digest";
const TRACKS_TOKEN: &str = "tracks-tool-token";
const QUIET_SUMMARY: &str = "Наблюдение digest: новых 0, ожидают 0";

#[derive(Clone, Copy, Debug)]
enum Kind {
    Stream,
    Rpc,
}

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

fn script(variable: &str, name: &str) -> PathBuf {
    let path = std::env::var(variable).map_or_else(|_| testdata().join(name), PathBuf::from);
    std::fs::canonicalize(path).expect("fake cli exists")
}

fn instance_dir() -> PathBuf {
    let dir =
        std::env::var("INSTANCE_DIR").map_or_else(|_| testdata().join("instance"), PathBuf::from);
    std::fs::canonicalize(dir).expect("instance dir")
}

fn runner_block(kind: Kind, root: &Path) -> String {
    let state = root.join("state");
    let env = format!(
        "      FAKE_CLI_LOG: {log}\n      FAKE_TOOL_CALLS: {calls}\n      HOME: {home}\n      AGENT_CONFIG_DIR: {config}\n",
        log = root.join("cli.log").display(),
        calls = root.join("tool-call.txt").display(),
        home = state.join("home").display(),
        config = state.join("agent").display(),
    );
    match kind {
        Kind::Stream => format!(
            "runner:
  kind: cli-stream
  args:
    base:
      - [\"--print-stream\"]
      - [\"--strict-tools\", \"--tool-config\", \"{{mcp_config}}\"]
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
      - [\"--allow\", \"{{allowed_tools}}\"]
      - [\"--deny\", \"{{denied_tools}}\"]
      - [\"--model\", \"{{model}}\"]
    new_session: [[\"--new-session\", \"{{session_id}}\"]]
    resume_session: [[\"--resume-session\", \"{{session_id}}\"]]
    warm: [[\"--stream-input\"]]
  guarantees:
    config_dir_env: AGENT_CONFIG_DIR
    arg_groups:
      - [\"--deny-unlisted\"]
      - [\"--builtin\", \"{{builtin_tools}}\"]
      - [\"--strict-tools\", \"--tool-config\", \"{{mcp_config}}\"]
  process:
    program: {program}
    model: test-model
    default_deny_tools: [shell, edit]
    env:
{env}",
            program = script("FAKE_STREAM_CLI", "fake-stream-cli.sh").display(),
        ),
        Kind::Rpc => format!(
            "runner:
  kind: cli-rpc
  args: [[\"serve-rpc\"]]
  mcp_server_args:
    - [\"--tool-server\", \"{{name}}={{url}}\"]
    - [\"--tool-server-token-env\", \"{{name}}={{token_env}}\"]
    - [\"--tool-server-tools\", \"{{name}}={{server_tools}}\"]
  thread_params:
    model: \"{{model}}\"
    instructions: \"{{system_prompt}}\"
    approvals: on-request
  guarantees:
    config_dir_env: AGENT_CONFIG_DIR
    params:
      approvals: on-request
  process:
    program: {program}
    model: test-model
    env:
{env}",
            program = script("FAKE_RPC_CLI", "fake-rpc-cli.sh").display(),
        ),
    }
}

fn config_text(kind: Kind, root: &Path, port: u16, shared: bool) -> String {
    let tracks = if shared {
        "tracks:\n  listen: 127.0.0.1:0\n  session_title: Треки\n"
    } else {
        ""
    };
    let session = if shared { "    session: tracks\n" } else { "" };
    format!(
        "instance: builtin
state_dir: {state}
persona_file: persona.md
mcp_servers:
  home:
    url: http://home.example.invalid/mcp
toolsets:
  home: [\"mcp__home__home_state\"]
channels:
  app: {{ toolsets: [home], mcp_servers: [home], process: warm }}
  telegram: {{ toolsets: [home], mcp_servers: [home], process: warm }}
  voice: {{ toolsets: [home], process: warm }}
  news: {{ toolsets: [], mcp_servers: [], skills: [] }}
{runner}api:
  listen: 127.0.0.1:{port}
  key_env: UNUSED
  completions_channel: voice
  sessions_channel: app
telegram:
  token_env: UNUSED_TOKEN
  owner_id_env: UNUSED_OWNER
  channel: telegram
{tracks}watches:
  - id: digest
    schedule: \"0 20 * * *\"
    timezone: UTC
    session_title: Digest
    channel: news
    timeout: 20s
    prompt: digest-report of the day
{session}",
        state = root.join("state").display(),
        runner = runner_block(kind, root),
    )
}

#[derive(Default)]
struct BotApi {
    updates: Mutex<VecDeque<Value>>,
    texts: Mutex<Vec<String>>,
    next: Mutex<i64>,
}

async fn bot_api(
    State(api): State<Arc<BotApi>>,
    UrlPath((_bot, method)): UrlPath<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if method == "getUpdates" {
        let ready: Vec<Value> = api.updates.lock().unwrap().drain(..).collect();
        if ready.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        return Json(json!({ "ok": true, "result": ready }));
    }
    if let Some(text) = body["text"].as_str() {
        api.texts.lock().unwrap().push(text.to_owned());
    }
    let mut next = api.next.lock().unwrap();
    *next += 1;
    Json(json!({ "ok": true, "result": { "message_id": *next } }))
}

struct ToolCall {
    url: String,
    token: String,
    offered: Vec<String>,
    config: String,
    note: bool,
}

struct Rig {
    kind: Kind,
    session: &'static str,
    root: tempfile::TempDir,
    config: Arc<InstanceConfig>,
    host: Arc<Host>,
    chat: Arc<Chat>,
    watches: Arc<Watches>,
    bot: Arc<BotApi>,
    update: Mutex<i64>,
    base: String,
    http: reqwest::Client,
    stop: CancellationToken,
}

impl Rig {
    async fn start(kind: Kind, shared: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::copy(
            instance_dir().join("persona.md"),
            root.path().join("persona.md"),
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut config =
            InstanceConfig::parse(&config_text(kind, root.path(), port, shared), root.path())
                .unwrap();
        mcp::register(&mut config, TOOL_TOKEN);
        agent_host::tracks::register(&mut config, TRACKS_TOKEN);
        config.validate().unwrap();
        let config = Arc::new(config);
        let runner: Arc<dyn Runner> = agent_host::build_runner(&config).unwrap();
        let host = Arc::new(Host::new(
            Arc::clone(&config),
            runner,
            Arc::new(Store::in_memory().unwrap()),
        ));
        let chat = agent_host::conversations::start(
            &host,
            Arc::new(home_chat::store::Store::in_memory().unwrap()),
            None,
        )
        .unwrap();
        if shared {
            chat.ensure_system_session(
                &home_chat::SystemSession {
                    id: "watch-digest".to_owned(),
                    title: "Digest".to_owned(),
                },
                home_chat::model::SessionKind::Watch,
            )
            .unwrap();
            chat.post("watch-digest", "card of the previous version")
                .unwrap();
            let tracks = agent_host::tracks::Tracks::start(
                Arc::clone(&host),
                Arc::clone(&chat),
                TRACKS_TOKEN.to_owned(),
                agent_host::watch::system_clock(),
            )
            .unwrap();
            let _first = host.tracks.set(tracks);
        }
        let watches = Watches::start(
            Arc::clone(&host),
            Arc::clone(&chat),
            agent_host::watch::system_clock(),
        )
        .unwrap();
        watches.set_tool_token(TOOL_TOKEN.to_owned());
        let _first = host.watches.set(Arc::clone(&watches));
        agent_host::conversations::retire_orphans(&config, &chat);
        let app = router(ApiState::with_chat(
            Arc::clone(&host),
            config.api.clone().unwrap(),
            KEY.to_owned(),
            Arc::clone(&chat),
        ));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let bot = Arc::new(BotApi::default());
        let bot_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bot_base = format!("http://{}", bot_listener.local_addr().unwrap());
        let bot_router = axum::Router::new()
            .route("/{bot}/{method}", post(bot_api))
            .with_state(Arc::clone(&bot));
        tokio::spawn(async move { axum::serve(bot_listener, bot_router).await.unwrap() });
        let client = TelegramClient::new(&bot_base, "TEST-TOKEN", None, Duration::ZERO).unwrap();
        let telegram = TelegramBot::new(
            client,
            Arc::clone(&host),
            Arc::clone(&chat),
            BotOptions {
                owner: OWNER,
                channel: "telegram".to_owned(),
                commands: Vec::new(),
                runner_commands: Vec::new(),
                quote_context: false,
                poll_timeout: Duration::ZERO,
                edit_interval: Duration::ZERO,
            },
        )
        .with_watches(Arc::clone(&watches));
        let stop = CancellationToken::new();
        tokio::spawn(telegram.run(stop.clone()));
        Self {
            kind,
            session: if shared { "tracks" } else { "watch-digest" },
            root,
            config,
            host,
            chat,
            watches,
            bot,
            update: Mutex::new(0),
            base: format!("http://127.0.0.1:{port}"),
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            stop,
        }
    }

    fn calls_path(&self) -> PathBuf {
        self.root.path().join("tool-call.txt")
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
        for _ in 0..1000 {
            if let Some(message) = self
                .chat
                .recent(session, 100)
                .unwrap()
                .into_iter()
                .find(|message| message.id == reply && message.status.is_final())
            {
                assert_eq!(message.status, Status::Done, "{message:?}");
                return message.text;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("reply {reply} did not settle");
    }

    fn owner_text(&self, text: &str) {
        let id = {
            let mut id = self.update.lock().unwrap();
            *id += 1;
            *id
        };
        self.bot.updates.lock().unwrap().push_back(json!({
            "update_id": id,
            "message": {
                "message_id": id + 100,
                "chat": { "id": OWNER, "type": "private" },
                "from": { "id": OWNER, "is_bot": false },
                "text": text,
            },
        }));
    }

    async fn bot_said(&self, expected: &str) {
        eventually(&format!("telegram said {expected:?}"), || {
            self.bot
                .texts
                .lock()
                .unwrap()
                .iter()
                .any(|text| text.contains(expected))
        })
        .await;
    }

    fn runs(&self) -> u64 {
        self.watches.statuses()[0].runs
    }

    async fn idle_after(&self, runs: u64) {
        eventually("watch run finished", || {
            let status = &self.watches.statuses()[0];
            status.runs > runs && !status.running
        })
        .await;
        let status = &self.watches.statuses()[0];
        assert!(status.last_error.is_none(), "{status:?}");
    }

    async fn take_tool_call(&self) -> ToolCall {
        let path = self.calls_path();
        eventually("the runner saw a tool call", || path.exists()).await;
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let fields: BTreeMap<&str, &str> = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect();
        let token = fields.get("token").copied().unwrap_or_default().to_owned();
        let note = fields.get("note") == Some(&"yes");
        let config_path = fields.get("config").copied().unwrap_or_default().to_owned();
        let tools = fields.get("tools").copied().unwrap_or_default();
        match self.kind {
            Kind::Rpc => ToolCall {
                url: fields.get("url").copied().unwrap_or_default().to_owned(),
                token,
                offered: serde_json::from_str::<Vec<String>>(tools)
                    .unwrap_or_else(|_| vec!["*".to_owned()]),
                config: config_path,
                note,
            },
            Kind::Stream => {
                let config: Value =
                    serde_json::from_str(&std::fs::read_to_string(fields["config"]).unwrap())
                        .unwrap();
                let server = &config["mcpServers"][mcp::SERVER];
                assert_eq!(
                    server["headers"]["Authorization"],
                    format!("Bearer ${{{}}}", mcp::TOKEN_ENV)
                );
                ToolCall {
                    url: server["url"].as_str().unwrap_or_default().to_owned(),
                    token,
                    offered: tools.split(',').map(str::to_owned).collect(),
                    config: config_path,
                    note,
                }
            }
        }
    }

    async fn rpc(&self, call: &ToolCall, body: &Value) -> Value {
        self.http
            .post(&call.url)
            .bearer_auth(&call.token)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .map(|text| serde_json::from_str(&text).unwrap())
            .unwrap()
    }

    async fn use_watch_run(&self, call: &ToolCall) {
        assert_eq!(
            call.url,
            format!("{}{}", self.base, mcp::PATH),
            "{:?}",
            self.kind
        );
        assert_eq!(call.token, TOOL_TOKEN, "{:?}", self.kind);
        assert!(
            call.offered
                .iter()
                .any(|tool| tool == "*" || tool == "watch_run" || tool == mcp::TOOL_PATTERN),
            "{:?}: watch_run not offered in {:?}",
            self.kind,
            call.offered
        );
        let listed = self
            .rpc(
                call,
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            )
            .await;
        assert!(
            listed["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "watch_run")
        );
        let runs = self.runs();
        let called = self
            .rpc(
                call,
                &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "watch_run", "arguments": { "id": "digest" } } }),
            )
            .await;
        let content: Value =
            serde_json::from_str(called["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(content["status"], "started", "{called}");
        self.idle_after(runs).await;
    }

    fn texts(&self, session: &str) -> Vec<(Role, String)> {
        self.chat
            .recent(session, 100)
            .unwrap()
            .into_iter()
            .map(|message| (message.role, message.text))
            .collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what}: not reached");
}

async fn app_chat_in_the_watch_session_offers_and_runs_the_watch(rig: &Rig) {
    let session = rig.session;
    let reply = rig.send(session, "c-watch", "use-watch-run, сделай дайджест");
    let _text = rig.settled(session, &reply).await;
    let call = rig.take_tool_call().await;
    assert!(call.note, "{:?}: no watch note in {session}", rig.kind);
    if matches!(rig.kind, Kind::Stream) {
        let channel = if session == "tracks" {
            "tracks.json"
        } else {
            "watch-digest.json"
        };
        assert!(call.config.ends_with(channel), "{}", call.config);
    }
    rig.use_watch_run(&call).await;
    assert!(
        rig.texts(session)
            .iter()
            .any(|(_, text)| text.starts_with(&format!("**{DIGEST_TITLE}**"))),
        "{:?}",
        rig.texts(session)
    );
}

async fn app_chat_in_another_session_offers_the_watch(rig: &Rig) {
    let reply = rig.send("main", "c-main", "use-watch-run please");
    let _text = rig.settled("main", &reply).await;
    let call = rig.take_tool_call().await;
    assert!(!call.note);
    rig.use_watch_run(&call).await;
}

async fn app_run_command_runs_the_watch(rig: &Rig) {
    let runs = rig.runs();
    let reply = rig.send("main", "c-run", "/run digest");
    let text = rig.settled("main", &reply).await;
    assert_eq!(text, text::STARTED_TEXT.replace("{id}", "digest"));
    rig.idle_after(runs).await;
    let reply = rig.send("main", "c-list", "/run");
    let text = rig.settled("main", &reply).await;
    assert!(text.contains("digest — Digest"), "{text}");
}

async fn telegram_text_offers_and_runs_the_watch(rig: &Rig) {
    rig.owner_text("use-watch-run from the phone");
    let call = rig.take_tool_call().await;
    rig.use_watch_run(&call).await;
}

async fn telegram_run_command_runs_the_watch(rig: &Rig) {
    let runs = rig.runs();
    rig.owner_text("/run digest");
    rig.bot_said(&text::STARTED_TEXT.replace("{id}", "digest"))
        .await;
    rig.idle_after(runs).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.bot
            .texts
            .lock()
            .unwrap()
            .iter()
            .all(|text| !text.contains("Наблюдение digest")),
        "a quiet run reached telegram"
    );
}

async fn api_run_runs_the_watch(rig: &Rig) {
    let response: Value = rig
        .http
        .post(format!("{}/api/watches/digest/run?wait=true", rig.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .map(|text| serde_json::from_str(&text).unwrap())
        .unwrap();
    assert_eq!(response["outcome"]["failures"], json!([]), "{response}");
}

async fn scheduled_run_runs_the_watch(rig: &Rig) {
    let outcome = rig.watches.run_scheduled("digest").await.unwrap();
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
}

async fn api_chat_turns_reach_the_app_even_when_the_client_leaves(rig: &Rig) {
    let session = rig.session;
    let _created = rig.host.store.create(session, "test", None);
    leave_after_first_frame(
        &rig.base,
        &format!("/api/sessions/{session}/chat/stream"),
        &json!({ "message": "slow digest-report from a script" }),
    )
    .await;
    eventually("the external turn reached the app", || {
        let texts = rig.texts(session);
        texts
            .iter()
            .any(|(role, text)| *role == Role::User && text == "slow digest-report from a script")
            && texts.iter().any(|(role, text)| {
                *role == Role::Assistant && text.starts_with(&format!("**{DIGEST_TITLE}**"))
            })
    })
    .await;
    if session == "watch-digest" {
        assert!(
            rig.texts(session)
                .iter()
                .all(|(_, text)| !text.contains("\"items\"")),
            "{:?}",
            rig.texts(session)
        );
    }
    eventually("the session is idle", || !rig.host.is_active(session)).await;
}

fn quiet_runs_post_nothing(rig: &Rig) {
    for session in [rig.session, "main"] {
        assert!(
            rig.texts(session)
                .iter()
                .all(|(_, text)| !text.contains(QUIET_SUMMARY)),
            "{session}: {:?}",
            rig.texts(session)
        );
    }
}

fn the_shared_session_replaces_the_watch_session(rig: &Rig) {
    let status = &rig.watches.statuses()[0];
    assert_eq!(status.session, rig.session);
    let active = rig.chat.sessions(false).unwrap().sessions;
    let ids: Vec<&str> = active.iter().map(|session| session.id.as_str()).collect();
    if rig.session == "tracks" {
        assert!(!ids.contains(&"watch-digest"), "{ids:?}");
        let archived = rig.chat.sessions(true).unwrap().sessions;
        let old = archived
            .iter()
            .find(|session| session.id == "watch-digest")
            .expect("the old watch session is archived");
        assert!(old.kind.is_none() && !old.pinned);
        assert_eq!(
            rig.texts("watch-digest")[0].1,
            "card of the previous version"
        );
        rig.chat.delete_session("watch-digest").unwrap();
    } else {
        assert!(ids.contains(&"watch-digest"), "{ids:?}");
    }
}

async fn leave_after_first_frame(base: &str, path: &str, body: &Value) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let address = base.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {KEY}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buffer = [0u8; 512];
    let read = stream.read(&mut buffer).await.unwrap();
    assert!(String::from_utf8_lossy(&buffer[..read]).starts_with("HTTP/1.1 200"));
    drop(stream);
}

async fn api_run_command_in_a_session_starts_the_watch(rig: &Rig) {
    let runs = rig.runs();
    let _created = rig.host.store.create("main", "test", None);
    let body = rig
        .http
        .post(format!("{}/api/sessions/main/chat/stream", rig.base))
        .bearer_auth(KEY)
        .header("content-type", "application/json")
        .body(json!({ "message": "/run digest" }).to_string())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        body.contains(&text::STARTED_TEXT.replace("{id}", "digest")),
        "{body}"
    );
    rig.idle_after(runs).await;
}

async fn exercise(kind: Kind, shared: bool) {
    let rig = Rig::start(kind, shared).await;
    assert!(rig.config.mcp_servers[mcp::SERVER].builtin);
    app_chat_in_the_watch_session_offers_and_runs_the_watch(&rig).await;
    app_chat_in_another_session_offers_the_watch(&rig).await;
    app_run_command_runs_the_watch(&rig).await;
    telegram_text_offers_and_runs_the_watch(&rig).await;
    telegram_run_command_runs_the_watch(&rig).await;
    api_run_runs_the_watch(&rig).await;
    scheduled_run_runs_the_watch(&rig).await;
    api_chat_turns_reach_the_app_even_when_the_client_leaves(&rig).await;
    api_run_command_in_a_session_starts_the_watch(&rig).await;
    quiet_runs_post_nothing(&rig);
    the_shared_session_replaces_the_watch_session(&rig);
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_offers_and_runs_watches_from_every_entry_point() {
    exercise(Kind::Stream, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_offers_and_runs_watches_from_every_entry_point() {
    exercise(Kind::Rpc, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_stream_runs_a_watch_that_delivers_into_the_tracks_session() {
    exercise(Kind::Stream, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_rpc_runs_a_watch_that_delivers_into_the_tracks_session() {
    exercise(Kind::Rpc, true).await;
}
