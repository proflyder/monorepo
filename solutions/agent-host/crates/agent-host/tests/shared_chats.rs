use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_host::api::{ApiState, PROBE_HEADER, router};
use agent_host::fake::FakeRunner;
use agent_host::host::Host;
use agent_host::store::Store;
use agent_host::{InstanceConfig, Runner};
use serde_json::{Value, json};

const KEY: &str = "shared-key";

fn config(context_turns: usize) -> InstanceConfig {
    let dir = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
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
"
    );
    InstanceConfig::parse(&text, &std::fs::canonicalize(dir).expect("dir")).expect("config")
}

struct Server {
    base: String,
    _task: tokio::task::JoinHandle<()>,
}

async fn start(context_turns: usize) -> Server {
    let config = Arc::new(config(context_turns));
    let runner: Arc<dyn Runner> = FakeRunner::new(config.instance.clone());
    let api = config.api.clone().expect("api");
    let host = Arc::new(Host::new(
        config,
        runner,
        Arc::new(Store::in_memory().expect("store")),
    ));
    let chat = agent_host::conversations::start(
        &host,
        Arc::new(home_chat::store::Store::in_memory().expect("chat store")),
        None,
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
    Server { base, _task: task }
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
    let text = request.send().await.expect("completion").text().await.expect("text");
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
    assert_eq!(speaker_texts(&server).await.len(), 4);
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
