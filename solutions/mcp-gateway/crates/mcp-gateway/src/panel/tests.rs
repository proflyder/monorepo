use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::catalog::{CatalogApi, Skill, UpstreamList, UpstreamToolset};
use super::history::{Health, HistoryApi, HistoryError, RelayClient};
use super::model::{self, MessagePage, MessageRow, SessionList};
use super::{Panel, Sources};
use agent_work::{
    AgentWork, ListWork, SendWork, Sent, StartWork, Started, Target, WorkError, WorkFuture,
    WorkList, WorkResult, WorkStatus,
};

use crate::domain::state::AgentMode;
use crate::tools::BoxFuture;

struct FixedList(Result<Value, WorkError>);

fn unused<T: Send + 'static>() -> WorkFuture<'static, T> {
    Box::pin(async { Err(WorkError::new("unused", "unused")) })
}

impl AgentWork for FixedList {
    fn targets(&self) -> WorkFuture<'_, Vec<Target>> {
        unused()
    }

    fn start(&self, _request: StartWork) -> WorkFuture<'_, Started> {
        unused()
    }

    fn status<'a>(&'a self, _id: &'a str) -> WorkFuture<'a, WorkStatus> {
        unused()
    }

    fn result<'a>(&'a self, _id: &'a str, _after: i64) -> WorkFuture<'a, WorkResult> {
        unused()
    }

    fn send(&self, _request: SendWork) -> WorkFuture<'_, Sent> {
        unused()
    }

    fn stop<'a>(&'a self, _id: &'a str) -> WorkFuture<'a, Value> {
        unused()
    }
}

impl WorkList for FixedList {
    fn list(&self, _query: ListWork) -> WorkFuture<'_, Value> {
        let listed = self.0.clone();
        Box::pin(async { listed })
    }
}

fn listing(listed: Result<Value, WorkError>) -> Arc<dyn WorkList> {
    Arc::new(FixedList(listed))
}

#[derive(Default)]
struct FakeHistory {
    health: Option<Health>,
    sessions: HashMap<&'static str, Value>,
    messages: HashMap<&'static str, Value>,
}

impl HistoryApi for FakeHistory {
    fn health(&self) -> BoxFuture<'_, Health> {
        let health = self.health.clone().unwrap_or(Health::RelayDown);
        Box::pin(async move { health })
    }

    fn sessions<'a>(&'a self, source: &'a str) -> BoxFuture<'a, Result<SessionList, HistoryError>> {
        Box::pin(async move {
            self.sessions
                .get(source)
                .map(|value| serde_json::from_value(value.clone()).expect("list"))
                .ok_or(HistoryError::AssistantFailed)
        })
    }

    fn messages<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Vec<MessageRow>, HistoryError>> {
        Box::pin(async move {
            self.messages
                .get(session)
                .map(|value| {
                    serde_json::from_value::<MessagePage>(value.clone())
                        .expect("messages")
                        .data
                })
                .ok_or(HistoryError::AssistantFailed)
        })
    }
}

fn panel(agents: Option<Arc<dyn WorkList>>, history: Option<FakeHistory>) -> Panel {
    Panel::new(Sources {
        agents,
        history: history.map(|history| Arc::new(history) as Arc<dyn HistoryApi>),
        catalog: None,
        mode: Arc::new(AgentMode::new()),
    })
}

fn message(id: i64, role: &str, content: &Value, timestamp: f64) -> Value {
    json!({"id": id, "role": role, "content": content, "timestamp": timestamp})
}

#[tokio::test]
async fn agents_are_listed_with_their_status() {
    let answer = json!({"threads": [
        {"threadId": "thr_1", "title": "Fix lights", "project": "Lab", "status": "active", "runtimeSeconds": 42, "updatedAt": 9},
        {"threadId": "thr_3", "title": null, "project": "Notes", "status": "waiting", "runtimeSeconds": null}
    ]});
    let agents = panel(Some(listing(Ok(answer))), None).agents().await;
    assert!(agents.available);
    let ids: Vec<&str> = agents
        .agents
        .iter()
        .map(|agent| agent.id.as_str())
        .collect();
    assert_eq!(ids, vec!["thr_1", "thr_3"]);
    assert_eq!(agents.agents[0].runtime_seconds, Some(42));
    assert_eq!(agents.agents[0].project, "Lab");
    assert_eq!(agents.agents[0].updated_at, Some(9));
    assert_eq!(agents.agents[1].status, "waiting");
}

#[tokio::test]
async fn agents_are_unavailable_without_a_server_or_on_a_refusal() {
    assert!(!panel(None, None).agents().await.available);
    let refused = WorkError::new("assistant_unavailable", "нет");
    assert!(
        !panel(Some(listing(Err(refused))), None)
            .agents()
            .await
            .available
    );
}

#[tokio::test]
async fn reports_are_the_answers_to_report_invocations() {
    let history = FakeHistory {
        sessions: HashMap::from([(
            model::TELEGRAM_SOURCE,
            json!({"data": [{"id": "tg_1", "last_active": 10.0}]}),
        )]),
        messages: HashMap::from([(
            "tg_1",
            json!({"data": [
                message(4, "assistant", &json!("Всё в порядке, token=abc123"), 130.5),
                message(3, "user", &json!("[IMPORTANT: The user has invoked the \"report\" skill, indicating ...]"), 100.0),
                message(2, "assistant", &json!("Привет"), 20.0),
                message(1, "user", &json!("привет"), 10.0)
            ]}),
        )]),
        ..FakeHistory::default()
    };
    let reports = panel(None, Some(history)).reports().await;
    assert!(reports.available);
    assert_eq!(reports.reports.len(), 1);
    let report = &reports.reports[0];
    assert_eq!(report.id, "3");
    assert_eq!(report.requested_at, 100);
    assert_eq!(report.completed_at, Some(130));
    assert!(report.text.starts_with("Всё в порядке"));
    assert!(!report.text.contains("abc123"));
    assert_eq!(report.channel, model::Channel::Telegram);
}

#[tokio::test]
async fn reports_are_found_in_every_channel_by_the_report_tool_call() {
    let tool_call = json!([{"id": "c1", "type": "function", "function": {"name": "mcp_infra_infra_report", "arguments": "{}"}}]);
    let history = FakeHistory {
        sessions: HashMap::from([
            (
                model::VOICE_SOURCE,
                json!({"data": [
                    {"id": "app_1", "last_active": 300.0},
                    {"id": "api-1", "last_active": 200.0}
                ]}),
            ),
            (model::TELEGRAM_SOURCE, json!({"data": []})),
        ]),
        messages: HashMap::from([
            (
                "app_1",
                json!({"data": [
                    message(1, "user", &json!("пришли отчёт по дому"), 290.0),
                    {"id": 2, "role": "assistant", "content": "", "timestamp": 291.0, "tool_calls": tool_call},
                    {"id": 3, "role": "tool", "content": "{}", "timestamp": 292.0, "tool_name": "mcp_infra_infra_report"},
                    message(4, "assistant", &json!("Дом: всё работает"), 293.0),
                    message(5, "user", &json!("спасибо"), 295.0),
                    message(6, "assistant", &json!("Пожалуйста"), 296.0)
                ]}),
            ),
            (
                "api-1",
                json!({"data": [
                    message(1, "user", &json!("как дела дома"), 190.0),
                    {"id": 2, "role": "tool", "content": "{}", "timestamp": 191.0, "tool_name": "mcp_infra_infra_report"},
                    message(3, "assistant", &json!("Всё в порядке"), 192.0)
                ]}),
            ),
        ]),
        ..FakeHistory::default()
    };
    let reports = panel(None, Some(history)).reports().await;
    assert!(reports.available);
    let found: Vec<(model::Channel, &str)> = reports
        .reports
        .iter()
        .map(|report| (report.channel, report.text.as_str()))
        .collect();
    assert_eq!(
        found,
        vec![
            (model::Channel::App, "Дом: всё работает"),
            (model::Channel::Voice, "Всё в порядке"),
        ]
    );
}

#[tokio::test]
async fn voice_reports_health_and_recent_exchanges_with_latency() {
    let history = FakeHistory {
        health: Some(Health::Up {
            version: "1.2".to_owned(),
            auth: model::AssistantAuth::from_health(&json!({
                "login": "ok",
                "auth": { "cli": "required", "mcp": { "home": "connected", "notes": "needs_auth" } },
            })),
        }),
        sessions: HashMap::from([(
            model::VOICE_SOURCE,
            json!({"data": [
                {"id": "api-aa", "last_active": 50.0},
                {"id": "app_chat", "last_active": 60.0},
                {"id": "api-older", "last_active": 40.0}
            ]}),
        )]),
        messages: HashMap::from([
            (
                "api-aa",
                json!({"data": [
                    message(1, "user", &json!("включи свет"), 50.0),
                    {"id": 2, "role": "assistant", "content": "", "timestamp": 50.4, "tool_calls": []},
                    message(3, "assistant", &json!([{"type": "text", "text": "Готово"}]), 51.25)
                ]}),
            ),
            (
                "api-older",
                json!({"data": [
                    message(7, "user", &json!("какая погода"), 40.0),
                    {"id": 8, "role": "assistant", "content": "", "timestamp": 45.0, "finish_reason": "error"}
                ]}),
            ),
        ]),
    };
    let voice = panel(None, Some(history)).voice().await;
    assert!(voice.relay_up && voice.assistant_up);
    assert_eq!(voice.assistant_version, "1.2");
    let auth = voice.auth.as_ref().unwrap();
    assert_eq!(auth.cli, "required");
    assert_eq!(
        auth.mcp
            .iter()
            .map(|server| (server.name.as_str(), server.status.as_str()))
            .collect::<Vec<_>>(),
        [("home", "connected"), ("notes", "needs_auth")]
    );
    assert_eq!(
        model::AssistantAuth::from_health(&json!({ "login": "ok" })).map(|auth| auth.cli),
        Some("ok".to_owned())
    );
    assert_eq!(model::AssistantAuth::from_health(&json!({})), None);
    assert!(!voice.agent_mode);
    assert!(voice.requests_available);
    assert_eq!(voice.requests.len(), 2);
    let latest = &voice.requests[0];
    assert_eq!(latest.text, "включи свет");
    assert_eq!(latest.reply.as_deref(), Some("Готово"));
    assert_eq!(latest.latency_ms, Some(1250));
    assert!(!latest.failed);
    let failed = &voice.requests[1];
    assert!(failed.failed);
    assert_eq!(failed.reply, None);
}

#[tokio::test]
async fn voice_without_a_relay_is_down_and_empty() {
    let voice = panel(None, None).voice().await;
    assert!(!voice.relay_up && !voice.assistant_up && !voice.requests_available);
    let assistant_down = FakeHistory {
        health: Some(Health::AssistantDown),
        ..FakeHistory::default()
    };
    let voice = panel(None, Some(assistant_down)).voice().await;
    assert!(voice.relay_up && !voice.assistant_up && !voice.requests_available);
}

#[test]
fn content_text_reads_strings_and_text_parts() {
    assert_eq!(model::content_text(&json!("  hi ")), "hi");
    assert_eq!(
        model::content_text(
            &json!([{"type": "text", "text": "a"}, {"type": "image_url"}, {"type": "text", "text": "b"}])
        ),
        "a\nb"
    );
    assert_eq!(model::content_text(&json!(null)), "");
}

#[tokio::test]
async fn the_routes_need_the_chat_module() {
    let owner = home_app_auth::sha256_hex("owner");
    let member = home_app_auth::sha256_hex("member");
    let record = |id: &str, sha256: String, owner: bool, modules: home_app_auth::Modules| {
        home_app_auth::TokenRecord {
            id: id.to_owned(),
            name: id.to_owned(),
            sha256,
            owner,
            modules: modules.ids().into_iter().map(str::to_owned).collect(),
        }
    };
    let snapshot = home_app_auth::AccessSnapshot {
        revision: 1,
        tokens: vec![
            record("owner", owner, true, home_app_auth::Modules::owner()),
            record("member", member, false, home_app_auth::Modules::member()),
        ],
    };
    let app = crate::server::router(crate::server::Options {
        auth_token: "mcp".to_owned(),
        voice_token: None,
        voice: None,
        access: Some(crate::server::AccessBinding {
            client: home_app_auth::AccessClient::fixed(snapshot),
        }),
        system: None,
        assistants: Some(Arc::new(crate::assistants::Assistants::new(
            "personal".to_owned(),
            vec![crate::assistants::Assistant {
                id: "personal".to_owned(),
                title: "Personal".to_owned(),
                chat: None,
                panel: Some(super::router(Arc::new(panel(None, None)))),
            }],
        ))),
        chat_alerts: None,
        groups: Vec::new(),
        deps: Arc::new(crate::system::tests::empty_deps()),
        metrics: Arc::new(crate::metrics::Metrics::new()),
        version: "test".to_owned(),
        ready: true,
    });
    let status = |token: &'static str, path: &'static str| {
        let app = app.clone();
        async move {
            let request = Request::get(path)
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .expect("request");
            app.oneshot(request).await.expect("response").status()
        }
    };
    for path in [
        "/v1/assistant/agents",
        "/v1/assistant/reports",
        "/v1/assistant/voice",
    ] {
        assert_eq!(status("owner", path).await, StatusCode::OK);
        assert_eq!(status("member", path).await, StatusCode::FORBIDDEN);
        assert_eq!(status("nope", path).await, StatusCode::UNAUTHORIZED);
    }
}

struct FixtureCatalog {
    available: bool,
}

fn upstream<T: serde::de::DeserializeOwned>(raw: &str) -> Vec<T> {
    serde_json::from_str::<UpstreamList<T>>(raw)
        .expect("fixture")
        .data
}

impl CatalogApi for FixtureCatalog {
    fn skills(&self) -> BoxFuture<'_, Result<Vec<Skill>, HistoryError>> {
        let result = self
            .available
            .then(|| upstream(SKILLS))
            .ok_or(HistoryError::AssistantFailed);
        Box::pin(async move { result })
    }

    fn toolsets(&self) -> BoxFuture<'_, Result<Vec<UpstreamToolset>, HistoryError>> {
        let result = self
            .available
            .then(|| upstream(TOOLSETS))
            .ok_or(HistoryError::RelayUnreachable);
        Box::pin(async move { result })
    }
}

const SKILLS: &str = include_str!("testdata/skills.json");
const TOOLSETS: &str = include_str!("testdata/toolsets.json");

fn catalog_panel(catalog: Option<FixtureCatalog>) -> Arc<Panel> {
    Arc::new(Panel::new(Sources {
        agents: None,
        history: None,
        catalog: catalog.map(|catalog| Arc::new(catalog) as Arc<dyn CatalogApi>),
        mode: Arc::new(AgentMode::new()),
    }))
}

async fn read(panel: Arc<Panel>, path: &str) -> (StatusCode, Value) {
    let response = super::router::<()>(panel)
        .oneshot(Request::get(path).body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, serde_json::from_slice(&bytes).expect("json"))
}

fn catalog_golden(name: &str, value: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/panel/testdata/contract")
        .join(format!("{name}.json"));
    let rendered = format!("{}\n", serde_json::to_string_pretty(value).expect("render"));
    if std::env::var_os("UPDATE_PANEL_GOLDEN").is_some() {
        std::fs::write(&path, &rendered).expect("write golden");
    }
    let expected = match name {
        "skills" => include_str!("testdata/contract/skills.json"),
        _ => include_str!("testdata/contract/toolsets.json"),
    };
    assert_eq!(rendered, expected, "{name} golden differs");
}

#[tokio::test]
async fn skills_are_grouped_by_category_then_name() {
    let (status, body) = read(
        catalog_panel(Some(FixtureCatalog { available: true })),
        "/v1/assistant/skills",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], true);
    let names: Vec<&str> = body["skills"]
        .as_array()
        .expect("skills")
        .iter()
        .filter_map(|skill| skill["name"].as_str())
        .collect();
    assert_eq!(names, ["notes", "alarm-helper", "report", "arxiv"]);
    assert!(body["skills"][0].get("category").is_none());
    catalog_golden("skills", &body);
}

#[tokio::test]
async fn toolsets_put_enabled_first_with_tool_counts_and_label_fallback() {
    let (_, body) = read(
        catalog_panel(Some(FixtureCatalog { available: true })),
        "/v1/assistant/toolsets",
    )
    .await;
    let toolsets = body["toolsets"].as_array().expect("toolsets");
    assert_eq!(toolsets[0]["name"], "web");
    assert_eq!(toolsets[0]["toolCount"], 2);
    assert_eq!(toolsets[1]["label"], "memory");
    assert_eq!(toolsets[2]["enabled"], false);
    catalog_golden("toolsets", &body);
}

#[tokio::test]
async fn an_unavailable_catalog_is_reported_without_a_server_error() {
    for catalog in [None, Some(FixtureCatalog { available: false })] {
        let panel = catalog_panel(catalog);
        let (status, skills) = read(Arc::clone(&panel), "/v1/assistant/skills").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(skills, json!({"available": false, "skills": []}));
        let (_, toolsets) = read(panel, "/v1/assistant/toolsets").await;
        assert_eq!(toolsets, json!({"available": false, "toolsets": []}));
    }
}

#[tokio::test]
async fn the_catalog_is_read_only() {
    let response = super::router::<()>(catalog_panel(None))
        .oneshot(
            Request::post("/v1/assistant/toolsets")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn the_relay_client_reads_the_catalog_with_the_relay_token() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let upstream = axum::Router::new()
        .route("/v1/skills", axum::routing::get(authorized_skills))
        .route(
            "/v1/toolsets",
            axum::routing::get(|| async { StatusCode::BAD_GATEWAY }),
        );
    tokio::spawn(async move { axum::serve(listener, upstream).await.expect("serve") });
    let client =
        RelayClient::new(&format!("http://{address}/"), "relay".to_owned()).expect("client");
    assert_eq!(client.skills().await.expect("skills").len(), 4);
    assert_eq!(client.toolsets().await, Err(HistoryError::AssistantFailed));
}

async fn authorized_skills(headers: HeaderMap) -> (StatusCode, &'static str) {
    let authorized = headers
        .get("authorization")
        .is_some_and(|value| value == "Bearer relay");
    if authorized {
        (StatusCode::OK, SKILLS)
    } else {
        (StatusCode::UNAUTHORIZED, "")
    }
}
