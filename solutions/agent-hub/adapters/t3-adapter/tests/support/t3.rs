use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use axum::{Json, Router};
use data_encoding::BASE64URL_NOPAD;
use futures_util::stream;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::net::TcpListener;
use tokio::sync::watch;

use super::CANARY;

const TIME: &str = "2026-01-01T00:00:00.000Z";

#[derive(Clone, Debug)]
pub struct FakeThread {
    pub id: String,
    pub title: String,
    pub status: &'static str,
    pub approval: bool,
    pub request: String,
    pub mode: String,
    pub answer: String,
    pub run_seconds: Option<i64>,
}

#[derive(Debug)]
struct Grant {
    code: String,
    challenge: String,
    client: String,
    access: String,
}

#[derive(Debug, Default)]
pub struct World {
    pub calls: Vec<(String, Value)>,
    pub threads: Vec<FakeThread>,
    pub accesses: Vec<String>,
    pub tokens: Vec<String>,
    pub cursors: Vec<(String, Value)>,
    pub granted: Option<&'static str>,
    pub revoked: u32,
    grants: Vec<Grant>,
    events: Vec<(String, Value)>,
    epoch: u32,
    issued: u32,
}

#[derive(Clone)]
struct Shared {
    world: Arc<Mutex<World>>,
    pulse: watch::Sender<u32>,
    origin: String,
}

pub struct FakeT3 {
    pub origin: String,
    shared: Shared,
}

impl Shared {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FakeT3 {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        let shared = Shared {
            world: Arc::default(),
            pulse: watch::channel(0).0,
            origin: origin.clone(),
        };
        let router = Router::new()
            .route("/oauth/mcp/register", post(register))
            .route("/oauth/mcp/decision", post(decide))
            .route("/oauth/mcp/token", post(token))
            .route("/oauth/mcp/revoke", post(revoke))
            .route("/mcp", post(mcp))
            .with_state(shared.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Self { origin, shared }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.shared.world()
    }

    pub fn put(&self, id: &str, status: &'static str, approval: bool) {
        let mut world = self.world();
        world.threads.retain(|thread| thread.id != id);
        world.threads.push(FakeThread {
            id: id.to_owned(),
            title: format!("{CANARY} title"),
            status,
            approval,
            request: String::new(),
            mode: "auto".to_owned(),
            answer: format!("{CANARY} answer"),
            run_seconds: None,
        });
        drop(world);
    }

    pub fn finish(&self, id: &str, run: &str, seconds: i64) {
        self.put(id, "idle", false);
        if let Some(thread) = self.world().threads.last_mut() {
            thread.run_seconds = Some(seconds);
        }
        self.emit(
            "thread.run_settled",
            id,
            &json!({ "outcome": "completed", "runId": run }),
        );
    }

    pub fn emit(&self, topic: &str, thread: &str, extra: &Value) {
        let mut data = json!({
            "type": topic, "threadId": thread, "occurredAt": TIME, "title": CANARY,
            "text": CANARY,
        });
        let fields = data.as_object_mut().expect("object");
        fields.extend(extra.as_object().expect("object").clone());
        self.world().events.push((topic.to_owned(), data));
        self.shared.pulse.send_modify(|_| {});
    }

    pub fn restart(&self) {
        let mut world = self.world();
        world.epoch += 1;
        world.events.clear();
        drop(world);
        self.shared.pulse.send_modify(|epoch| *epoch += 1);
    }

    pub fn forget_tokens(&self) {
        self.world().tokens.clear();
        self.shared.pulse.send_modify(|epoch| *epoch += 1);
    }

    pub fn tools(&self) -> Vec<String> {
        let world = self.world();
        world.calls.iter().map(|(tool, _)| tool.clone()).collect()
    }
}

async fn register(Json(client): Json<Value>) -> Json<Value> {
    assert_eq!(client["token_endpoint_auth_method"], "none");
    assert!(client["redirect_uris"][0].is_string());
    Json(json!({ "client_id": "client-1" }))
}

async fn decide(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Json<Value> {
    assert_eq!(headers[header::ORIGIN], shared.origin.as_str());
    let request: Value = serde_json::from_slice(&body).expect("decision");
    let (asked, decision) = (&request["authorization"], &request["decision"]);
    assert_eq!(asked["resource"], format!("{}/mcp", shared.origin));
    assert_eq!(asked["code_challenge_method"], "S256");
    assert_eq!(decision["_tag"], "pairing-code");
    assert_eq!(decision["code"], "PAIRING");
    let text = |value: &Value| value.as_str().expect("text").to_owned();
    let mut world = shared.world();
    let code = format!("code-{}", world.accesses.len());
    world.accesses.push(text(&decision["access"]));
    world.grants.push(Grant {
        code: code.clone(),
        challenge: text(&asked["code_challenge"]),
        client: text(&asked["client_id"]),
        access: text(&decision["access"]),
    });
    drop(world);
    let redirect = format!(
        "{}?code={code}&state={}&iss={}",
        text(&asked["redirect_uri"]),
        text(&asked["state"]),
        shared.origin.replace(':', "%3A").replace('/', "%2F"),
    );
    Json(json!({ "redirectTo": redirect }))
}

fn form(body: &str) -> HashMap<String, String> {
    let uri = format!("/?{body}").parse().expect("form");
    Query::try_from_uri(&uri).expect("form").0
}

async fn token(State(shared): State<Shared>, body: String) -> Json<Value> {
    let form = form(&body);
    let mut world = shared.world();
    let position = world
        .grants
        .iter()
        .position(|grant| grant.code == form["code"])
        .expect("a known code");
    let grant = world.grants.remove(position);
    let challenge = BASE64URL_NOPAD.encode(&Sha256::digest(&form["code_verifier"]));
    assert_eq!(grant.challenge, challenge);
    assert_eq!(grant.client, form["client_id"]);
    world.issued += 1;
    let token = format!("secret-token-{}", world.issued);
    world.tokens.push(token.clone());
    let granted = world.granted;
    drop(world);
    let scope = granted.unwrap_or(if grant.access == "read-only" {
        "orchestration:read"
    } else {
        "orchestration:read orchestration:operate"
    });
    Json(json!({
        "access_token": token, "token_type": "Bearer", "expires_in": 2_592_000, "scope": scope,
    }))
}

async fn revoke(State(shared): State<Shared>, body: String) {
    let form = form(&body);
    let mut world = shared.world();
    world.tokens.retain(|token| *token != form["token"]);
    world.revoked += 1;
}

async fn mcp(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let authorization = headers[header::AUTHORIZATION].to_str().expect("header");
    let known = shared
        .world()
        .tokens
        .iter()
        .any(|token| authorization == format!("Bearer {token}"));
    if !known {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let request: Value = serde_json::from_slice(&body).expect("request");
    let params = &request["params"];
    assert_eq!(
        headers["mcp-method"],
        request["method"].as_str().expect("method")
    );
    assert_eq!(headers["mcp-name"], params["name"].as_str().expect("name"));
    assert_eq!(
        params["_meta"]["io.modelcontextprotocol/protocolVersion"],
        headers["mcp-protocol-version"].to_str().expect("version")
    );
    let name = params["name"].as_str().expect("name").to_owned();
    if request["method"] == "events/stream" {
        return follow(shared, name, &params["cursor"]);
    }
    let content = shared.world().call(&name, &params["arguments"]);
    let result = content.map_or_else(
        || json!({ "isError": true, "content": [{ "type": "text", "text": CANARY }] }),
        |content| json!({ "content": [], "structuredContent": content }),
    );
    Json(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result })).into_response()
}

fn accepted_arguments(tool: &str) -> &'static [&'static str] {
    match tool {
        "t3_thread_launch" => &[
            "projectId",
            "title",
            "modelSelection",
            "runtimeMode",
            "workspaceStrategy",
            "message",
            "clientRequestId",
        ],
        "t3_thread_list" => &[
            "projectId",
            "allProjects",
            "includeSubagents",
            "statuses",
            "clientRequestId",
            "cursor",
            "limit",
        ],
        "t3_project_list" => &["cursor", "limit"],
        "t3_thread_read" => &["threadId", "view", "limit", "runLimit", "maxCharsPerItem"],
        "t3_thread_send" => &["threadId", "message", "mode", "clientRequestId"],
        "t3_thread_interrupt" => &["threadId", "stop", "clientRequestId"],
        _ => panic!("the adapter must not call {tool}"),
    }
}

fn projects(arguments: &Value) -> Value {
    let first = arguments["cursor"] == 0;
    let number = u8::from(!first) + 1;
    json!({
        "projects": [{
            "id": format!("p-{number}"), "title": "Project",
            "workspaceRoot": format!("/work/{number}"), "scripts": [],
        }],
        "nextCursor": first.then_some(1),
    })
}

impl World {
    fn call(&mut self, tool: &str, arguments: &Value) -> Option<Value> {
        for name in arguments.as_object().expect("arguments").keys() {
            assert!(accepted_arguments(tool).contains(&name.as_str()), "{name}");
        }
        self.calls.push((tool.to_owned(), arguments.clone()));
        match tool {
            "t3_thread_launch" => Some(self.launch(arguments)),
            "t3_thread_list" => Some(self.list(arguments)),
            "t3_project_list" => Some(projects(arguments)),
            _ => {
                let id = arguments["threadId"].as_str().expect("thread");
                let thread = self.threads.iter_mut().find(|thread| thread.id == id)?;
                match tool {
                    "t3_thread_send" => thread.status = "running",
                    "t3_thread_interrupt" => thread.status = "interrupted",
                    _ => {}
                }
                Some(thread.page())
            }
        }
    }

    fn launch(&mut self, arguments: &Value) -> Value {
        let strategy = arguments["workspaceStrategy"]["type"].as_str();
        assert!(matches!(strategy, Some("worktree" | "root")));
        let id = format!("mcp:launch:{}", self.threads.len());
        self.threads.push(FakeThread {
            id: id.clone(),
            title: arguments["title"].as_str().expect("title").to_owned(),
            status: "running",
            approval: false,
            request: arguments["clientRequestId"]
                .as_str()
                .expect("request")
                .to_owned(),
            mode: arguments["runtimeMode"].as_str().expect("mode").to_owned(),
            answer: format!("{CANARY} answer"),
            run_seconds: None,
        });
        json!({ "threadId": id, "runId": "run-1", "status": "running" })
    }

    fn list(&self, arguments: &Value) -> Value {
        let request = arguments["clientRequestId"].as_str();
        let matching: Vec<_> = self
            .threads
            .iter()
            .filter(|thread| request.is_none_or(|request| thread.request == request))
            .filter(|thread| {
                arguments["statuses"]
                    .as_array()
                    .is_none_or(|statuses| statuses.contains(&json!(thread.status)))
            })
            .collect();
        let from = usize::try_from(arguments["cursor"].as_u64().unwrap_or(0)).expect("cursor");
        let page: Vec<_> = matching
            .iter()
            .skip(from)
            .take(1)
            .map(|thread| {
                json!({
                    "threadId": thread.id, "title": thread.title, "status": thread.status,
                    "waitingForInput": thread.approval, "updatedAt": TIME,
                })
            })
            .collect();
        let next = from + page.len();
        json!({
            "projectId": null, "threads": page,
            "nextCursor": (next < matching.len()).then_some(next),
        })
    }
}

impl FakeThread {
    fn page(&self) -> Value {
        let ended = jiff::Timestamp::now();
        let runs = self.run_seconds.map_or_else(
            || json!([]),
            |seconds| {
                let started = ended - jiff::SignedDuration::from_secs(seconds);
                json!([
                    { "runId": "run-next", "ordinal": 3, "startedAt": null },
                    { "runId": "run-1", "ordinal": 2, "startedAt": started.to_string() },
                ])
            },
        );
        json!({
            "recentRuns": runs,
            "thread": {
                "threadId": self.id, "projectId": "p-1", "runtimeMode": self.mode,
                "title": self.title, "status": self.status, "runCount": 1,
                "pendingRequestCount": u8::from(self.approval), "updatedAt": TIME,
            },
            "items": [
                { "position": 1, "type": "user_message", "text": CANARY, "textTruncated": false },
                {
                    "position": 2, "type": "assistant_message", "text": self.answer,
                    "textTruncated": false,
                },
            ],
        })
    }
}

fn follow(shared: Shared, topic: String, cursor: &Value) -> Response {
    let mut world = shared.world();
    world.cursors.push((topic.clone(), cursor.clone()));
    let epoch = world.epoch;
    let asked = cursor.as_str().and_then(|text| {
        let (epoch, position) = text.split_once('.')?;
        Some((epoch.parse::<u32>().ok()?, position.parse::<usize>().ok()?))
    });
    let truncated = asked.is_some_and(|(asked, _)| asked != epoch);
    let position = match asked {
        Some((_, position)) if !truncated => position,
        Some(_) => 0,
        None => world.events.len(),
    };
    drop(world);
    let active = json!({
        "method": "notifications/events/active",
        "params": {
            "cursor": format!("{epoch}.{position}"), "truncated": truncated, "heartbeatMs": 15000,
        },
    });
    let mut pulse = shared.pulse.subscribe();
    let started = *pulse.borrow_and_update();
    let state = (shared, topic, position, Some(active), pulse);
    let events = stream::unfold(state, move |mut state| async move {
        if let Some(active) = state.3.take() {
            return Some((message(&active), state));
        }
        loop {
            if *state.4.borrow_and_update() != started {
                return None;
            }
            let next = {
                let world = state.0.world();
                world.events.get(state.2).cloned()
            };
            let Some((topic, data)) = next else {
                state.4.changed().await.ok()?;
                continue;
            };
            state.2 += 1;
            if topic != state.1 {
                continue;
            }
            let event = json!({
                "method": "notifications/events/event",
                "params": {
                    "eventId": format!("evt_{epoch}_{}", state.2), "name": topic,
                    "timestamp": jiff::Timestamp::now().to_string(), "data": data,
                    "cursor": format!("{epoch}.{}", state.2),
                },
            });
            return Some((message(&event), state));
        }
    });
    let content_type = [(header::CONTENT_TYPE, "text/event-stream")];
    (content_type, Body::from_stream(events)).into_response()
}

fn message(content: &Value) -> Result<Bytes, Infallible> {
    Ok(format!("event: message\ndata: {content}\n\n").into())
}
