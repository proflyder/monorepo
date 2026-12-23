use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_host::api::{ApiState, PROBE_HEADER, router};
use agent_host::fake::{FakeReply, FakeRunner};
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::{Event, FailureKind, InstanceConfig, Runner};
use serde_json::{Value, json};

const KEY: &str = "shared-key";

fn config(context_turns: usize, alerts: bool) -> InstanceConfig {
    let dir = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    let alerts_block = if alerts {
        "  alerts:\n    title: Алерты\n"
    } else {
        ""
    };
    let text = format!(
        "
instance: shared
state_dir: state
persona_file: persona.md
channels:
  app: {{}}
  voice: {{}}
runner:
  kind: fake
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: voice
  sessions_channel: app
chat:
  speaker:
    title: Колонка
    context_turns: {context_turns}
{alerts_block}"
    );
    InstanceConfig::parse(&text, &std::fs::canonicalize(dir).expect("dir")).expect("config")
}

struct Server {
    base: String,
    host: Arc<Host>,
    _media: tempfile::TempDir,
    _task: tokio::task::JoinHandle<()>,
}

async fn start(context_turns: usize) -> Server {
    start_with(context_turns, false).await
}

async fn start_with(context_turns: usize, alerts: bool) -> Server {
    start_on(FakeRunner::new(), context_turns, alerts).await
}

async fn start_on(runner: Arc<dyn Runner>, context_turns: usize, alerts: bool) -> Server {
    let config = Arc::new(config(context_turns, alerts));
    let api = config.api.clone().expect("api");
    let host = Arc::new(Host::new(
        config,
        runner,
        Arc::new(Store::in_memory().expect("store")),
    ));
    let probed_host = Arc::clone(&host);
    let media_dir = tempfile::tempdir().expect("media dir");
    let media = home_chat::media::MediaStore::open(media_dir.path()).expect("media");
    let chat = agent_host::conversations::start(
        &host,
        Arc::new(home_chat::store::Store::in_memory().expect("chat store")),
        Some(Arc::new(media)),
    )
    .expect("chat");
    let state = ApiState::with_chat(host, api, KEY.to_owned(), chat);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let task = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.expect("serve");
    });
    Server {
        base,
        host: probed_host,
        _media: media_dir,
        _task: task,
    }
}

fn http() -> reqwest::Client {
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .expect("client")
}

async fn call(
    server: &Server,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = http()
        .request(method, format!("{}{path}", server.base))
        .bearer_auth(KEY);
    if let Some(body) = body {
        request = request
            .header("Content-Type", "application/json")
            .body(body.to_string());
    }
    let response = request.send().await.expect("response");
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn speak(server: &Server, text: &str, probe: bool) -> String {
    let mut request = http()
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(json!({ "messages": [{ "role": "system", "content": "be brief" }, { "role": "user", "content": text }] }).to_string());
    if probe {
        request = request.header(PROBE_HEADER, "smoke");
    }
    let text = request
        .send()
        .await
        .expect("completion")
        .text()
        .await
        .expect("text");
    let body: Value = serde_json::from_str(&text).expect("json");
    body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn speaker_texts(server: &Server) -> Vec<String> {
    let (_, page) = call(
        server,
        reqwest::Method::GET,
        "/v1/chat/messages?session=speaker",
        None,
    )
    .await;
    page["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|message| message["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn voice_turns_land_in_the_pinned_speaker_session() {
    let server = start(6).await;
    assert_eq!(
        speak(&server, "включи свет", false).await,
        "new: включи свет"
    );
    assert_eq!(speak(&server, "и музыку", false).await, "resumed: и музыку");
    let (_, listed) = call(&server, reqwest::Method::GET, "/v1/chat/sessions", None).await;
    let first = &listed["sessions"][0];
    assert_eq!(
        (first["id"].as_str(), first["kind"].as_str()),
        (Some("speaker"), Some("speaker"))
    );
    assert_eq!(first["title"], "Колонка");
    assert_eq!(first["pinned"], true);
    assert_eq!(
        speaker_texts(&server).await,
        [
            "включи свет",
            "new: включи свет",
            "и музыку",
            "resumed: и музыку"
        ]
    );
    let probe = speak(&server, "ping", true).await;
    assert!(probe.ends_with("ping"), "{probe}");
    let again = speak(&server, "ping", true).await;
    assert!(again.starts_with("new: "), "{again}");
    assert_eq!(speaker_texts(&server).await.len(), 4);
    let leftovers: Vec<String> = server
        .host
        .store
        .list(None, 100, 0)
        .expect("sessions")
        .into_iter()
        .map(|row| row.id)
        .filter(|id| id.starts_with("chat_"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let (status, _) = call(
        &server,
        reqwest::Method::DELETE,
        "/v1/chat/sessions/speaker",
        None,
    )
    .await;
    assert_eq!(status, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_can_write_into_the_speaker_session() {
    let server = start(6).await;
    let (status, sent) = call(
        &server,
        reqwest::Method::POST,
        "/v1/chat/messages",
        Some(json!({ "clientId": "app-1", "sessionId": "speaker", "text": "из приложения" })),
    )
    .await;
    assert_eq!(status, 200, "{sent}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while speaker_texts(&server).await.last().map(String::as_str) != Some("new: из приложения")
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{:?}",
            speaker_texts(&server).await
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(speak(&server, "голосом", false).await, "resumed: голосом");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_voice_window_rotates_with_a_recap_of_the_last_turns() {
    let server = start(2).await;
    speak(&server, "раз", false).await;
    speak(&server, "два", false).await;
    let rotated = speak(&server, "три", false).await;
    assert_eq!(
        rotated,
        "new: Earlier conversation:\nuser: раз\nassistant: new: раз\nuser: два\nassistant: resumed: два\n\nтри"
    );
    assert_eq!(speak(&server, "четыре", false).await, "resumed: четыре");
    assert_eq!(speaker_texts(&server).await.len(), 8);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_voice_prompt_rotates_the_speaker_session_with_a_recap() {
    let fake = FakeRunner::new();
    fake.set_prompt_fingerprint("first");
    let server = start_on(Arc::clone(&fake) as Arc<dyn Runner>, 6, false).await;
    speak(&server, "раз", false).await;
    assert_eq!(speak(&server, "два", false).await, "resumed: два");
    fake.set_prompt_fingerprint("second");
    let rotated = speak(&server, "да", false).await;
    assert!(
        rotated.starts_with("new: Earlier conversation:\nuser: раз"),
        "{rotated}"
    );
    assert!(rotated.ends_with("\n\nда"), "{rotated}");
    assert_eq!(speak(&server, "три", false).await, "resumed: три");
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_conversations_appear_in_the_shared_list() {
    let server = start(6).await;
    let conversation = json!({
        "session": { "id": "app_old", "title": "Старый чат", "kind": null, "pinned": false, "archived": false, "createdAt": 1, "updatedAt": 2 },
        "messages": [
            { "id": "m1", "clientId": "c1", "role": "user", "kind": "text", "text": "Привет", "replyTo": null, "requestId": null, "status": "done", "error": null, "createdAt": 1, "updatedAt": 1, "attachments": null, "transcript": null, "alert": null, "alertKey": null },
            { "id": "m2", "clientId": null, "role": "assistant", "kind": "text", "text": "Здравствуй", "replyTo": null, "requestId": "m1", "status": "done", "error": null, "createdAt": 2, "updatedAt": 2, "attachments": null, "transcript": null, "alert": null, "alertKey": null }
        ]
    });
    let (status, body) = call(
        &server,
        reqwest::Method::POST,
        "/v1/import/chat/conversations",
        Some(conversation.clone()),
    )
    .await;
    assert_eq!((status, body["imported"].as_u64()), (200, Some(2)));
    let (_, again) = call(
        &server,
        reqwest::Method::POST,
        "/v1/import/chat/conversations",
        Some(conversation),
    )
    .await;
    assert_eq!(again["imported"], 0);
    let (_, listed) = call(&server, reqwest::Method::GET, "/v1/chat/sessions", None).await;
    let titles: Vec<&str> = listed["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .filter_map(|session| session["title"].as_str())
        .collect();
    assert_eq!(titles, ["Колонка", "Старый чат"]);
    let unauthorized = http()
        .get(format!("{}/v1/chat/sessions", server.base))
        .send()
        .await
        .expect("response");
    assert_eq!(unauthorized.status().as_u16(), 401);
}

fn legacy_gateway_store(dir: &std::path::Path) -> mcp_gateway::shared_chat::migration::Source {
    use home_chat::model::{Kind, Status};
    use home_chat::store::{NewTurn, Store as ChatStore, Update};
    let database = dir.join("chat-work.sqlite");
    let media_dir = dir.join("media");
    let media = home_chat::media::MediaStore::open(&media_dir).expect("media");
    let note = media
        .save("f_note", "text/plain", "note.txt", b"disk is full")
        .expect("attachment");
    let legacy = ChatStore::open(&database).expect("legacy store");
    legacy
        .create_session("app_old", Some("Старый чат"), 1_000)
        .expect("session");
    legacy
        .insert_turn(&NewTurn {
            session_id: "app_old",
            client_id: "c-old",
            text: "что в файле?",
            kind: Kind::File,
            attachments: &[note],
            reply_to: None,
            user_id: "m_old_user".to_owned(),
            reply_id: "m_old_reply".to_owned(),
            now: 1_000,
        })
        .expect("turn");
    legacy
        .update(
            "m_old_reply",
            &Update {
                text: Some("Диск заполнен."),
                status: Status::Done,
                error: None,
                now: 2_000,
            },
        )
        .expect("reply");
    mcp_gateway::shared_chat::migration::Source {
        database,
        media: media_dir,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gateway_history_moves_into_the_instance_and_is_served_through_the_proxy() {
    use mcp_gateway::assistants::Upstream;
    use mcp_gateway::shared_chat::{migration::Migration, proxy};
    let server = start(6).await;
    let dir = tempfile::tempdir().expect("dir");
    let source = legacy_gateway_store(dir.path());
    let before = std::fs::read(&source.database).expect("legacy bytes");
    let upstream = Upstream {
        url: server.base.clone(),
        token: KEY.to_owned(),
    };
    let report = Migration::new(&upstream)
        .expect("migration")
        .run(&source)
        .await
        .expect("run");
    assert_eq!(
        (report.sessions, report.messages, report.attachments),
        (1, 2, 1)
    );
    assert!(!source.pending());
    assert_eq!(
        std::fs::read(&source.database).expect("legacy bytes"),
        before
    );
    let again = Migration::new(&upstream)
        .expect("migration")
        .run(&source)
        .await
        .expect("rerun");
    assert_eq!(again.messages, 0);

    let app = proxy::router(Arc::new(proxy::ChatProxy::new(&upstream).expect("proxy")));
    let page = proxied(&app, "GET", "/v1/chat/messages?session=app_old").await;
    let texts: Vec<&str> = page["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter_map(|message| message["text"].as_str())
        .collect();
    assert_eq!(texts, ["что в файле?", "Диск заполнен."]);
    assert_eq!(page["messages"][0]["attachments"][0]["name"], "note.txt");
    let file = proxied_bytes(&app, "/v1/chat/attachments/f_note").await;
    assert_eq!(file, b"disk is full");
    let deleted = proxied(&app, "DELETE", "/v1/chat/sessions/app_old").await;
    assert_eq!(deleted["deleted"], "app_old");
}

async fn proxied(app: &axum::Router, method: &str, uri: &str) -> Value {
    use tower::ServiceExt as _;
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .body(axum::body::Body::empty())
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn proxied_bytes(app: &axum::Router, uri: &str) -> Vec<u8> {
    use tower::ServiceExt as _;
    let request = axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body")
        .to_vec()
}

#[tokio::test(flavor = "multi_thread")]
async fn alertmanager_webhooks_land_in_the_shared_chats() {
    let server = start_with(6, true).await;
    let alert = json!({
        "status": "firing",
        "alerts": [{
            "status": "firing",
            "labels": {"alertname": "KubePodCrashLooping", "severity": "critical"},
            "annotations": {"summary": "scheduler restarts"},
            "startsAt": "2026-11-20T08:00:00Z",
            "endsAt": "0001-01-01T00:00:00Z",
            "fingerprint": "a1b2c3d4e5f60718"
        }]
    });
    let (status, body) = call(
        &server,
        reqwest::Method::POST,
        "/v1/chat/alerts",
        Some(alert.clone()),
    )
    .await;
    assert_eq!((status, body["accepted"].clone()), (200, json!(1)));
    let (status, _) = call(&server, reqwest::Method::POST, "/v1/chat/alerts", None).await;
    assert_eq!(status, 400);
}

fn firing_alert() -> Value {
    json!({
        "status": "firing",
        "alerts": [{
            "status": "firing",
            "labels": {"alertname": "DiskFull", "severity": "warning"},
            "annotations": {"summary": "disk almost full"},
            "startsAt": "2026-11-20T08:00:00Z",
            "endsAt": "0001-01-01T00:00:00Z",
            "fingerprint": "f00dfeed00000001"
        }]
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_land_in_the_alerts_session_pinned_under_the_speaker() {
    let server = start_with(6, true).await;
    let (status, _) = call(
        &server,
        reqwest::Method::POST,
        "/v1/chat/alerts",
        Some(firing_alert()),
    )
    .await;
    assert_eq!(status, 200);
    let (_, listed) = call(&server, reqwest::Method::GET, "/v1/chat/sessions", None).await;
    let sessions = listed["sessions"].as_array().expect("sessions");
    let heads: Vec<(&str, &str)> = sessions
        .iter()
        .map(|session| {
            (
                session["id"].as_str().unwrap_or_default(),
                session["kind"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(heads, [("speaker", "speaker"), ("home-app", "alerts")]);
    assert_eq!(sessions[1]["title"], "Алерты");
    assert_eq!(sessions[1]["pinned"], true);
    assert_eq!(sessions[1]["preview"]["kind"], "alert");
    let (status, _) = call(
        &server,
        reqwest::Method::DELETE,
        "/v1/chat/sessions/home-app",
        None,
    )
    .await;
    assert_eq!(status, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_instance_without_alerts_has_no_alerts_session_or_webhook() {
    let server = start(6).await;
    let (status, _) = call(
        &server,
        reqwest::Method::POST,
        "/v1/chat/alerts",
        Some(firing_alert()),
    )
    .await;
    assert_eq!(status, 404);
    let (_, listed) = call(&server, reqwest::Method::GET, "/v1/chat/sessions", None).await;
    let ids: Vec<&str> = listed["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .map(|session| session["id"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(ids, ["speaker"]);
}

fn failing(kind: FailureKind) -> FakeReply {
    FakeReply::Events(vec![
        Event::TextDelta {
            text: "Включаю".to_owned(),
        },
        Event::failed(kind, "boom"),
    ])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_voice_turn_names_the_cause_even_after_partial_text() {
    let fake = FakeRunner::new();
    let server = start_on(Arc::clone(&fake) as Arc<dyn Runner>, 6, false).await;
    for kind in [FailureKind::Auth, FailureKind::RateLimited] {
        fake.script(failing(kind));
        assert_eq!(speak(&server, "свет", false).await, kind.text());
    }
    fake.script(failing(FailureKind::Timeout));
    let streamed = http()
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(
            json!({ "stream": true, "messages": [{ "role": "user", "content": "свет" }] })
                .to_string(),
        )
        .send()
        .await
        .expect("completion")
        .text()
        .await
        .expect("text");
    let spoken: String = streamed
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|data| serde_json::from_str::<Value>(data).ok())
        .filter_map(|chunk| {
            chunk["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(spoken, format!("Включаю\n{}", FailureKind::Timeout.text()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_rotation_keeps_the_recap_and_a_good_one_drops_the_old_session() {
    let fake = FakeRunner::new();
    let server = start_on(Arc::clone(&fake) as Arc<dyn Runner>, 2, false).await;
    speak(&server, "раз", false).await;
    speak(&server, "два", false).await;
    let first = server.host.runner_session("speaker").expect("session");
    fake.script(FakeReply::FailBeforeInit("no process".to_owned()));
    assert_eq!(
        speak(&server, "три", false).await,
        FailureKind::Agent.text()
    );
    assert!(server.host.runner_session("speaker").is_some());
    let next = speak(&server, "четыре", false).await;
    assert!(
        next.starts_with("new: Earlier conversation:\nuser: два"),
        "{next}"
    );
    assert!(next.ends_with("\n\nчетыре"), "{next}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while server.host.runner_session("speaker").is_some() || fake.session(&first).is_some() {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(server.host.runner_session("speaker-g1").is_some());
}
