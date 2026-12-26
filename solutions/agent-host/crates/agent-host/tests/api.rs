use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_host::agents::Agents;
use agent_host::api::{ApiState, router};
use agent_host::bb_tools::{BbTools, Bridge};
use agent_host::config::{Backend, BbDefaults};
use agent_host::fake::FakeRunner;
use agent_host::host::Host;
use agent_host::runner::BoxFuture;
use agent_host::store::Store;
use agent_host::{InstanceConfig, Runner};
use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkFuture,
    WorkList, WorkResult, WorkState, WorkStatus,
};
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use mcp_gateway::agents::AssistantWork;
use mcp_gateway::assistants::Upstream;
use mcp_gateway::panel::catalog::{CatalogApi, toolsets as gateway_toolsets};
use mcp_gateway::panel::history::{Health, HistoryApi, RelayClient};
use serde_json::{Value, json};
use tower::ServiceExt;

const KEY: &str = "contract-key";

fn instance_dir() -> PathBuf {
    let path = std::env::var("INSTANCE_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/instance"),
        PathBuf::from,
    );
    std::fs::canonicalize(path).expect("instance dir")
}

fn config() -> InstanceConfig {
    let text = "
instance: contract
state_dir: state
persona_file: persona.md
skills:
  dir: skills
  enabled: [report]
mcp_servers:
  home:
    url: http://home.example.invalid/mcp
    description: Home Assistant
  infra:
    url: http://infra.example.invalid/mcp
toolsets:
  home: [\"mcp__home__*\"]
channels:
  app:
    toolsets: [home]
    mcp_servers: [home]
  voice:
    toolsets: [home]
runner:
  kind: fake
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  model_id: agent
  completions_channel: voice
  sessions_channel: app
";
    InstanceConfig::parse(text, &instance_dir()).expect("config")
}

struct Server {
    base: String,
    _task: tokio::task::JoinHandle<()>,
}

async fn start() -> Server {
    start_with(None).await
}

async fn start_with(login: Option<agent_host::login::LoginState>) -> Server {
    start_scripted(login, &[]).await
}

async fn start_scripted(
    login: Option<agent_host::login::LoginState>,
    replies: &[agent_host::fake::FakeReply],
) -> Server {
    let config = Arc::new(config());
    let fake = FakeRunner::new();
    for reply in replies {
        fake.script(reply.clone());
    }
    let runner: Arc<dyn Runner> = fake;
    let store = Arc::new(Store::in_memory().expect("store"));
    let api = config.api.clone().expect("api");
    let mut host = Host::new(config, runner, store);
    if let Some(login) = login {
        host.login = Arc::new(login);
    }
    let state = ApiState::new(host, api, KEY.to_owned());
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

async fn get(server: &Server, path: &str) -> (u16, Value) {
    let response = http()
        .get(format!("{}{path}", server.base))
        .bearer_auth(KEY)
        .send()
        .await
        .expect("get");
    let status = response.status().as_u16();
    (
        status,
        serde_json::from_str(&response.text().await.unwrap_or_default()).unwrap_or(Value::Null),
    )
}

async fn completion(server: &Server, body: &Value) -> reqwest::Response {
    http()
        .post(format!("{}/v1/chat/completions", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(serde_json::to_string(body).unwrap())
        .send()
        .await
        .expect("completion")
}

fn sse_data(body: &str) -> Vec<String> {
    body.split("\n\n")
        .filter_map(|block| block.lines().find_map(|line| line.strip_prefix("data: ")))
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn health_models_capabilities_and_auth() {
    let server = start().await;
    let health: Value = http()
        .get(format!("{}/health", server.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
        .parse::<Value>()
        .unwrap();
    assert_eq!(health["status"], "ok");
    let unauthorized = http()
        .get(format!("{}/v1/models", server.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status().as_u16(), 401);
    let wrong = http()
        .get(format!("{}/v1/models", server.base))
        .bearer_auth("nope")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 401);
    let (status, models) = get(&server, "/v1/models").await;
    assert_eq!(status, 200);
    assert_eq!(models["object"], "list");
    assert_eq!(models["data"][0]["id"], "agent");
    let (_, capabilities) = get(&server, "/v1/capabilities").await;
    assert_eq!(capabilities["features"]["chat_completions"], true);
    let relay = RelayClient::new(&server.base, KEY.to_owned()).expect("relay");
    assert!(matches!(relay.health().await, Health::Up { version, .. } if !version.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn catalog_is_read_by_the_gateway_client() {
    let server = start().await;
    let relay = RelayClient::new(&server.base, KEY.to_owned()).expect("relay");
    let skills = relay.skills().await.expect("skills");
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].name, "report");
    assert_eq!(
        skills[0].description,
        "Collect a short status report from the allowed tools."
    );
    let toolsets = gateway_toolsets(Some(relay.toolsets().await));
    assert!(toolsets.available);
    let names: Vec<(&str, bool)> = toolsets
        .toolsets
        .iter()
        .map(|toolset| (toolset.name.as_str(), toolset.enabled))
        .collect();
    assert!(names.contains(&("home", true)), "{names:?}");
    assert!(names.contains(&("mcp-home", true)), "{names:?}");
    assert!(names.contains(&("mcp-infra", false)), "{names:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn completions_stream_and_continue_through_the_voice_proxy() {
    let server = start().await;
    let upstream =
        voice_proxy::relay::Upstream::new(&server.base, Duration::from_secs(20)).expect("upstream");
    let proxy = Arc::new(voice_proxy::api::Proxy::new(voice_proxy::api::Options {
        targets: voice_proxy::relay::Targets::new(),
        upstream,
        reasoning_effort: "low".to_owned(),
        max_body: 10 << 20,
        cancel_phrases: Vec::new(),
        repair: None,
        router: None,
        clock: Arc::new(voice_proxy::domain::SystemClock),
    }));
    let body = json!({ "model": "agent", "stream": true, "messages": [{ "role": "user", "content": "hello" }] });
    let request = Request::post("/v1/chat/completions")
        .header("Authorization", format!("Bearer {KEY}"))
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream")
        .body(Body::from(body.to_string()))
        .expect("request");
    let response = proxy.router().oneshot(request).await.expect("proxy");
    assert_eq!(response.status().as_u16(), 200);
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let text = String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    let data = sse_data(&text);
    assert_eq!(data.last().map(String::as_str), Some("[DONE]"), "{text}");
    let content: String = data[..data.len() - 1]
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("chunk"))
        .inspect(|chunk| assert_eq!(chunk["object"], "chat.completion.chunk"))
        .filter_map(|chunk| {
            chunk["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(content, "new: hello");

    let follow_up = json!({
        "model": "agent",
        "messages": [
            { "role": "user", "content": "hello" },
            { "role": "assistant", "content": "new: hello" },
            { "role": "user", "content": "again" },
        ],
    });
    let response: Value =
        serde_json::from_str(&completion(&server, &follow_up).await.text().await.unwrap())
            .expect("response");
    let reply = response["choices"][0]["message"]["content"].clone();
    assert_eq!(
        reply.as_str().unwrap_or_default(),
        "resumed: again",
        "continued conversation reuses the session"
    );
    let (_, sessions) = get(&server, "/api/sessions?source=api_server").await;
    assert_eq!(
        sessions["data"].as_array().map(Vec::len),
        Some(1),
        "{sessions}"
    );

    let fresh = json!({ "messages": [{ "role": "system", "content": "be short" }, { "role": "user", "content": "other" }] });
    let response: Value =
        serde_json::from_str(&completion(&server, &fresh).await.text().await.unwrap())
            .expect("response");
    let reply = response["choices"][0]["message"]["content"].clone();
    assert!(
        reply
            .as_str()
            .unwrap_or_default()
            .starts_with("new: Caller instructions:"),
        "{reply}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn completions_reject_bad_requests() {
    let server = start().await;
    let response = completion(&server, &json!({ "messages": [] })).await;
    assert_eq!(response.status().as_u16(), 400);
    let response = completion(
        &server,
        &json!({ "messages": [{ "role": "assistant", "content": "x" }] }),
    )
    .await;
    assert_eq!(response.status().as_u16(), 400);
}

async fn stream_turn(server: &Server, session: &str, message: Value) -> String {
    http()
        .post(format!(
            "{}/api/sessions/{session}/chat/stream",
            server.base
        ))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(serde_json::to_string(&json!({ "message": message })).unwrap())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn session_history_is_read_by_the_gateway_panel_client() {
    let server = start().await;
    let created = http()
        .post(format!("{}/api/sessions", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(serde_json::to_string(&json!({ "id": "home-app", "title": "Home app" })).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(created.status().as_u16(), 201);
    stream_turn(&server, "home-app", json!("use a tool please")).await;
    stream_turn(
        &server,
        "home-app",
        json!([{ "type": "text", "text": "second" }]),
    )
    .await;

    let relay = RelayClient::new(&server.base, KEY.to_owned()).expect("relay");
    let list = relay.sessions("api_server").await.expect("sessions");
    assert!(
        list.data
            .iter()
            .any(|row| row.id == "home-app" && row.last_active.is_some())
    );
    let messages = relay.messages("home-app").await.expect("messages");
    let roles: Vec<&str> = messages.iter().map(|row| row.role.as_str()).collect();
    assert_eq!(roles, ["user", "tool", "assistant", "user", "assistant"]);
    assert_eq!(messages[2].content, json!("new: use a tool please"));
    assert_eq!(messages[2].finish_reason.as_deref(), Some("stop"));
    assert_eq!(messages[1].tool_name.as_deref(), Some("fake_tool"));
}

#[tokio::test(flavor = "multi_thread")]
async fn session_endpoints_follow_the_wire_contract() {
    let server = start().await;
    let create = |body: Value| {
        let base = server.base.clone();
        async move {
            http()
                .post(format!("{base}/api/sessions"))
                .bearer_auth(KEY)
                .header("Content-Type", "application/json")
                .body(serde_json::to_string(&body).unwrap())
                .send()
                .await
                .unwrap()
        }
    };
    let created = create(json!({ "id": "app_1", "title": "One" })).await;
    assert_eq!(created.status().as_u16(), 201);
    let created: Value = created.text().await.unwrap().parse().unwrap();
    assert_eq!(created["object"], "assistant.session");
    assert_eq!(created["session"]["id"], "app_1");
    assert_eq!(
        create(json!({ "id": "app_1" })).await.status().as_u16(),
        409
    );
    assert_eq!(
        create(json!({ "id": "bad id!" })).await.status().as_u16(),
        400
    );
    let (status, _) = get(&server, "/api/sessions/missing/messages").await;
    assert_eq!(status, 404);
    let stream = http()
        .post(format!("{}/api/sessions/missing/chat/stream", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(serde_json::to_string(&json!({ "message": "x" })).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status().as_u16(), 404);

    let stream = http()
        .post(format!("{}/api/sessions/app_1/chat/stream", server.base))
        .bearer_auth(KEY)
        .header("Content-Type", "application/json")
        .body(
            serde_json::to_string(&json!({ "message": "hello", "system_message": "ignored" }))
                .unwrap(),
        )
        .send()
        .await
        .unwrap();
    let text = stream.text().await.unwrap();
    let names: Vec<&str> = text
        .split("\n\n")
        .filter_map(|block| block.lines().find_map(|line| line.strip_prefix("event: ")))
        .collect();
    assert_eq!(
        names,
        [
            "run.started",
            "message.started",
            "assistant.delta",
            "assistant.delta",
            "assistant.completed",
            "run.completed",
            "done"
        ]
    );
    let first: Value = serde_json::from_str(&sse_data(&text)[0]).unwrap();
    assert_eq!(first["session_id"], "app_1");
    assert_eq!(first["seq"], 1);
    assert!(first["run_id"].as_str().unwrap().starts_with("run_"));

    let deleted: Value = http()
        .delete(format!("{}/api/sessions/app_1", server.base))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
        .parse::<Value>()
        .unwrap();
    assert_eq!(
        deleted,
        json!({ "object": "assistant.session.deleted", "id": "app_1", "deleted": true })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn health_reports_login_and_smoke_respects_it() {
    let server = start().await;
    let health: Value = http()
        .get(format!("{}/health", server.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(health["login"], "unknown");
    let options = agent_host::smoke::SmokeOptions {
        url: server.base.clone(),
        key: KEY.to_owned(),
        text: "ping".into(),
        timeout: Duration::from_secs(10),
        retry_window: Duration::ZERO,
    };
    assert_eq!(
        agent_host::smoke::run(&options).await,
        Ok(agent_host::smoke::Outcome::Reply("new: ping".into()))
    );

    let missing = std::env::temp_dir().join("agent-host-no-credentials.json");
    let server = start_with(Some(agent_host::login::LoginState::with_file(Some(
        missing,
    ))))
    .await;
    let health: Value = http()
        .get(format!("{}/health", server.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(health["login"], "required");
    let options = agent_host::smoke::SmokeOptions {
        url: server.base.clone(),
        ..options
    };
    assert_eq!(
        agent_host::smoke::run(&options).await,
        Ok(agent_host::smoke::Outcome::LoginRequired)
    );
    let wrong = agent_host::smoke::SmokeOptions {
        key: "wrong".into(),
        ..options
    };
    let unknown = start().await;
    let wrong = agent_host::smoke::SmokeOptions {
        url: unknown.base.clone(),
        ..wrong
    };
    assert!(agent_host::smoke::run(&wrong).await.is_err());
}

const BASE_CONFIG: &str = "
instance: compat
state_dir: state
persona_file: persona.md
channels:
  app: {}
runner:
  kind: fake
api:
  listen: 127.0.0.1:0
  key_env: UNUSED
  completions_channel: app
  sessions_channel: app
";

#[test]
fn fields_from_a_newer_release_are_ignored_and_reported() {
    let text = format!(
        "{BASE_CONFIG}  future_api_knob: 3\nfuture_top_level: on\nworkspace:\n  url_env: WORKSPACE_URL\n  branch_from_the_future: X\n"
    );
    let config = InstanceConfig::parse(&text, &instance_dir()).expect("config");
    assert_eq!(
        config.ignored_fields,
        [
            "api.future_api_knob",
            "future_top_level",
            "workspace.branch_from_the_future"
        ]
    );
}

#[test]
fn unknown_fields_in_isolation_sections_still_fail() {
    for (section, text) in [
        (
            "mcp_servers",
            format!(
                "{BASE_CONFIG}mcp_servers:\n  home:\n    url: http://home.example.invalid/mcp\n    bypass_auth: true\n"
            ),
        ),
        (
            "channels",
            BASE_CONFIG.replace("  app: {}\n", "  app: { allow_everything: true }\n"),
        ),
        (
            "egress",
            format!(
                "{BASE_CONFIG}egress:\n  listen: 127.0.0.1:3128\n  allow_hosts: [a.example]\n  allow_all: true\n"
            ),
        ),
    ] {
        let error = InstanceConfig::parse(&text, &instance_dir()).expect_err(section);
        assert!(error.to_string().contains(section), "{section}: {error}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn health_lists_the_ignored_fields() {
    let text = format!("{BASE_CONFIG}future_top_level: on\n");
    let config = Arc::new(InstanceConfig::parse(&text, &instance_dir()).expect("config"));
    let runner: Arc<dyn Runner> = FakeRunner::new();
    let api = config.api.clone().expect("api");
    let host = Host::new(config, runner, Arc::new(Store::in_memory().expect("store")));
    let app = router(ApiState::new(host, api, KEY.to_owned()));
    let response = app
        .oneshot(
            Request::get("/health")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let health: Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(
        health["config"]["ignored_fields"],
        json!(["future_top_level"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn completions_stream_speaks_only_the_final_reply() {
    use agent_host::runner::Event;
    let server = start_scripted(
        None,
        &[agent_host::fake::FakeReply::Events(vec![
            Event::TextDelta {
                text: "Calling the phone. ".into(),
            },
            Event::ToolStarted {
                id: "t1".into(),
                name: "phone_find".into(),
            },
            Event::ToolCompleted {
                id: "t1".into(),
                name: "phone_find".into(),
                ok: false,
            },
            Event::TextDelta {
                text: "Could not reach the phone.".into(),
            },
            Event::Completed {
                text: "Could not reach the phone.".into(),
                usage: None,
            },
        ])],
    )
    .await;
    let body = json!({ "model": "agent", "stream": true, "messages": [{ "role": "user", "content": "find the phone" }] });
    let text = completion(&server, &body).await.text().await.unwrap();
    let data = sse_data(&text);
    let content: String = data[..data.len() - 1]
        .iter()
        .filter_map(|line| {
            serde_json::from_str::<Value>(line).expect("chunk")["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(content, "Could not reach the phone.");
}

#[tokio::test(flavor = "multi_thread")]
async fn smoke_treats_provider_quota_as_degraded_without_retrying() {
    use agent_host::runner::{Event, FailureKind};
    let server = start_scripted(
        None,
        &[agent_host::fake::FakeReply::Events(vec![Event::failed(
            FailureKind::RateLimited,
            "usage limit reached",
        )])],
    )
    .await;
    let options = agent_host::smoke::SmokeOptions {
        url: server.base.clone(),
        key: KEY.to_owned(),
        text: "ping".into(),
        timeout: Duration::from_secs(10),
        retry_window: Duration::from_secs(600),
    };
    let started = std::time::Instant::now();
    assert_eq!(
        agent_host::smoke::run(&options).await,
        Ok(agent_host::smoke::Outcome::Degraded(
            agent_host::smoke::PROVIDER_QUOTA
        ))
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn smoke_still_fails_on_auth_and_agent_errors() {
    use agent_host::runner::{Event, FailureKind};
    for kind in [FailureKind::Auth, FailureKind::Crash] {
        let server = start_scripted(
            None,
            &[agent_host::fake::FakeReply::Events(vec![Event::failed(
                kind, "boom",
            )])],
        )
        .await;
        let options = agent_host::smoke::SmokeOptions {
            url: server.base.clone(),
            key: KEY.to_owned(),
            text: "ping".into(),
            timeout: Duration::from_secs(10),
            retry_window: Duration::ZERO,
        };
        let error = agent_host::smoke::run(&options).await.unwrap_err();
        assert!(error.contains("agent failure"), "{error}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn non_stream_completion_reports_failure_kind() {
    use agent_host::runner::{Event, FailureKind};
    let server = start_scripted(
        None,
        &[agent_host::fake::FakeReply::Events(vec![Event::failed(
            FailureKind::RateLimited,
            "usage limit reached",
        )])],
    )
    .await;
    let body = json!({ "model": "agent", "messages": [{ "role": "user", "content": "hi" }] });
    let reply: Value = completion(&server, &body)
        .await
        .text()
        .await
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(reply["agent_failure"]["kind"], "rate_limited");
    assert_eq!(
        reply["choices"][0]["message"]["content"],
        FailureKind::RateLimited.text()
    );
}

struct OneTask;

impl AgentWork for OneTask {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        let lab = Target {
            id: "lab".to_owned(),
            name: "lab".to_owned(),
            ..Target::default()
        };
        Box::pin(async { Ok(vec![lab]) })
    }

    fn start(&self, request: StartWork) -> WorkFuture<'_, Started> {
        Box::pin(async move {
            Ok(Started {
                id: request.idempotency_key,
                repeated: false,
                detail: json!({ "text": request.text }),
            })
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> WorkFuture<'a, WorkStatus> {
        Box::pin(async move {
            Ok(WorkStatus {
                state: WorkState::WaitsForOwner,
                detail: json!({ "threadId": id }),
            })
        })
    }

    fn result<'a>(&'a self, _: &'a str, after: i64) -> WorkFuture<'a, WorkResult> {
        Box::pin(async move {
            Ok(WorkResult {
                state: WorkState::Finished,
                cursor: Some(after + 1),
                spoken: None,
                text: "done".to_owned(),
                detail: Value::Null,
            })
        })
    }

    fn send(&self, _: SendWork) -> WorkFuture<'_, Sent> {
        Box::pin(async { Err(WorkError::new("no_grant", "access is closed")) })
    }

    fn stop<'a>(&'a self, id: &'a str) -> WorkFuture<'a, Value> {
        Box::pin(async move { Ok(json!({ "threadId": id })) })
    }
}

impl WorkList for OneTask {
    fn list(&self, _: ListWork) -> WorkFuture<'_, Value> {
        Box::pin(async {
            Ok(json!({ "threads": [
                { "threadId": "k1", "project": "lab", "status": "running", "updatedAt": 7 },
            ] }))
        })
    }
}

struct NoBridge;

impl Bridge for NoBridge {
    fn call(&self, _: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { panic!("bb is not asked while the hub is chosen") })
    }
}

async fn gateway_client(key: &str, agents: bool) -> AssistantWork {
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(config());
    let store = Arc::new(Store::in_memory().expect("store"));
    let api = config.api.clone().expect("api");
    let host = Host::new(config, FakeRunner::new(), Arc::clone(&store));
    if agents {
        let threads = BbTools::new(Arc::new(NoBridge), BbDefaults::default());
        let tools = Agents::new(threads, "token".to_owned())
            .with_hub(Some(Arc::new(OneTask)), None)
            .starting_in(Backend::Hub)
            .with_titles(store);
        let _first = host.agents.set(Arc::new(tools));
    }
    let state = ApiState::new(host, api, KEY.to_owned());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router(state)).await });
    AssistantWork::new(&Upstream {
        url,
        token: key.to_owned(),
    })
    .expect("client")
}

#[tokio::test]
async fn the_gateway_works_with_agents_through_the_assistant() {
    let work = gateway_client(KEY, true).await;
    assert_eq!(work.targets().await.expect("targets")[0].id, "lab");
    let order = StartWork {
        target: Some("lab".to_owned()),
        title: Some("Fix the alarm".to_owned()),
        text: "fix".to_owned(),
        idempotency_key: "k1".to_owned(),
        ..StartWork::default()
    };
    let started = work.start(order).await.expect("start");
    assert_eq!((started.id.as_str(), started.repeated), ("k1", false));
    let status = work.status("k1").await.expect("status");
    assert_eq!(status.state, WorkState::WaitsForOwner);
    let result = work.result("k1", 4).await.expect("result");
    assert_eq!((result.cursor, result.text.as_str()), (Some(5), "done"));
    let closed = work.send(SendWork::default()).await.expect_err("closed");
    assert_eq!(closed, WorkError::new("no_grant", "access is closed"));
    work.stop("k1").await.expect("stop");
    let listed = mcp_gateway::agents::threads(&work, ListWork::default())
        .await
        .expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "Fix the alarm");
    assert_eq!(listed[0].updated_at, Some(7));
}

#[tokio::test]
async fn agent_calls_need_the_key_and_an_instance_with_agents() {
    let stranger = gateway_client("wrong-key", true).await;
    let refused = stranger.targets().await.expect_err("wrong key");
    assert_eq!(refused.code, "assistant_unavailable");
    let empty = gateway_client(KEY, false).await;
    let refused = empty.targets().await.expect_err("no agents");
    assert_eq!(refused.code, "not_enrolled");
}
