use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};

use crate::config::{BB_SERVER, BB_TOKEN_ENV, BbConfig, BbDefaults, InstanceConfig, McpServer};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_PROMPT_BYTES: usize = 12 * 1024;
const MAX_TITLE_CHARS: usize = 80;
const STATUS_LIMIT: u64 = 100;

pub trait Bridge: Send + Sync {
    fn call(&self, request: Value) -> crate::runner::BoxFuture<'_, Result<Value, String>>;
}

pub struct SshBridge {
    runner: forced_ssh::SshRunner,
}

impl SshBridge {
    pub fn from_env(config: &BbConfig) -> Result<Self, String> {
        let address = std::env::var(&config.address_env)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if address.is_empty() {
            return Err(format!("{} is not set", config.address_env));
        }
        Ok(Self {
            runner: forced_ssh::SshRunner::new(forced_ssh::Options {
                address,
                user: config.user.clone(),
                key_file: config.key_file.clone(),
                known_hosts_file: config.known_hosts_file.clone(),
                command: "bb-dispatch".to_owned(),
                timeout: Some(Duration::from_secs(config.timeout_s)),
                max_answer_bytes: Some(1 << 20),
                max_stderr_bytes: None,
            }),
        })
    }
}

impl Bridge for SshBridge {
    fn call(&self, request: Value) -> crate::runner::BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let payload = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
            let answer = self
                .runner
                .run(&payload)
                .await
                .map_err(|error| format!("bb bridge {}", error.class().as_str()))?;
            serde_json::from_slice(&answer.stdout)
                .map_err(|_| "bb bridge returned a malformed answer".to_owned())
        })
    }
}

pub struct BbTools {
    bridge: Arc<dyn Bridge>,
    defaults: BbDefaults,
    token: String,
}

#[must_use]
pub fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn register(config: &mut InstanceConfig, token: &str) {
    let Some(bb) = &config.bb else {
        return;
    };
    let url = format!("http://{}/mcp", bb.listen);
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer ${{{BB_TOKEN_ENV}}}"),
    );
    config.mcp_servers.insert(
        BB_SERVER.to_owned(),
        McpServer {
            url,
            token_env: None,
            headers,
            builtin: true,
            description: Some("bb threads of this instance's profiles".to_owned()),
            login: None,
        },
    );
    if let Some(process) = config.process_mut() {
        process
            .secret_env
            .0
            .insert(BB_TOKEN_ENV.to_owned(), token.to_owned());
    }
}

impl BbTools {
    #[must_use]
    pub fn new(bridge: Arc<dyn Bridge>, defaults: BbDefaults, token: String) -> Arc<Self> {
        Arc::new(Self {
            bridge,
            defaults,
            token,
        })
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new().route("/mcp", post(handle)).with_state(self)
    }

    async fn plugin(&self, method: &str, params: Value) -> Result<Value, String> {
        let answer = self
            .bridge
            .call(json!({ "method": method, "params": params }))
            .await?;
        if answer["ok"].as_bool() == Some(true) {
            Ok(answer["result"].clone())
        } else {
            Err(format!(
                "{}: {}",
                answer["code"].as_str().unwrap_or("bridge_error"),
                answer["speech"]
                    .as_str()
                    .unwrap_or("bb refused the request")
            ))
        }
    }

    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        let text = |key: &str| {
            args[key]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let thread = || text("thread_id").ok_or_else(|| "thread_id is required".to_owned());
        match name {
            "bb_threads" => {
                let mut params =
                    json!({ "limit": args["limit"].as_u64().unwrap_or(20).clamp(1, STATUS_LIMIT) });
                if let Some(hours) = args["recent_hours"].as_u64() {
                    params["recentHours"] = json!(hours.clamp(1, 168));
                }
                self.plugin("status", params).await
            }
            "bb_thread_status" => {
                let id = thread()?;
                let result = self
                    .plugin("status", json!({ "limit": STATUS_LIMIT }))
                    .await?;
                result["threads"]
                    .as_array()
                    .and_then(|threads| {
                        threads
                            .iter()
                            .find(|row| row["threadId"] == id || row["id"] == id)
                    })
                    .cloned()
                    .ok_or_else(|| format!("thread {id} is not visible to this instance"))
            }
            "bb_thread_start" => self.start(args).await,
            "bb_thread_send" => {
                let id = thread()?;
                let message = text("text").ok_or("text is required")?;
                if message.len() > MAX_PROMPT_BYTES {
                    return Err("text is too long".into());
                }
                self.plugin(
                    "send",
                    json!({ "threadId": id, "text": message, "idempotencyKey": uuid::Uuid::new_v4().to_string() }),
                )
                .await
            }
            "bb_thread_result" => {
                let id = thread()?;
                let after = args["after_seq"].as_u64().unwrap_or(0);
                self.plugin("turn_result", json!({ "threadId": id, "afterSeq": after }))
                    .await
            }
            "bb_thread_stop" => {
                let id = thread()?;
                self.plugin("stop", json!({ "threadId": id })).await
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    async fn start(&self, args: &Value) -> Result<Value, String> {
        let text = |key: &str| {
            args[key]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let prompt = text("prompt").ok_or("prompt is required")?;
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err("prompt is too long".into());
        }
        let wanted = text("project")
            .map(str::to_owned)
            .or_else(|| self.defaults.project.clone())
            .ok_or("project is required: no default project is configured")?;
        let targets = self.plugin("targets", json!({})).await?;
        let project = targets["projects"]
            .as_array()
            .and_then(|projects| {
                projects.iter().find(|row| {
                    row["projectId"] == wanted.as_str()
                        || row["name"]
                            .as_str()
                            .is_some_and(|name| name.eq_ignore_ascii_case(&wanted))
                })
            })
            .ok_or_else(|| format!("project {wanted} is not available to this instance"))?;
        let choice = choose(project, args, &self.defaults)?;
        let title: String = text("title")
            .unwrap_or_else(|| prompt.lines().next().unwrap_or("task"))
            .chars()
            .take(MAX_TITLE_CHARS)
            .collect();
        self.plugin(
            "spawn",
            json!({
                "profile": project["profile"],
                "projectId": project["projectId"],
                "providerId": choice.provider,
                "model": choice.model,
                "reasoningLevel": choice.reasoning,
                "title": title,
                "prompt": prompt,
                "idempotencyKey": uuid::Uuid::new_v4().to_string(),
            }),
        )
        .await
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Choice {
    pub provider: String,
    pub model: String,
    pub reasoning: String,
}

pub fn choose(project: &Value, args: &Value, defaults: &BbDefaults) -> Result<Choice, String> {
    let pick = |key: &str, default: &Option<String>| {
        args[key]
            .as_str()
            .map(str::to_owned)
            .filter(|value| !value.is_empty())
            .or_else(|| default.clone())
    };
    let providers = project["providers"].as_array().cloned().unwrap_or_default();
    let provider = match pick("provider", &defaults.provider) {
        Some(id) => providers
            .iter()
            .find(|row| row["providerId"] == id.as_str())
            .ok_or_else(|| format!("provider {id} is not allowed for this project"))?,
        None => providers
            .first()
            .ok_or("no provider is allowed for this project")?,
    };
    let models = provider["models"].as_array().cloned().unwrap_or_default();
    let model = match pick("model", &defaults.model) {
        Some(id) => models
            .iter()
            .find(|row| row["model"] == id.as_str())
            .ok_or_else(|| format!("model {id} is not offered by the provider"))?,
        None => models.first().ok_or("the provider offers no model")?,
    };
    let levels: Vec<&str> = model["reasoningLevels"]
        .as_array()
        .map(|levels| levels.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let reasoning = pick("reasoning_level", &defaults.reasoning_level)
        .filter(|level| levels.contains(&level.as_str()))
        .or_else(|| model["defaultReasoningLevel"].as_str().map(str::to_owned))
        .or_else(|| levels.first().map(|level| (*level).to_owned()))
        .ok_or("the model has no reasoning level")?;
    Ok(Choice {
        provider: provider["providerId"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        model: model["model"].as_str().unwrap_or_default().to_owned(),
        reasoning,
    })
}

#[must_use]
pub fn tool_list() -> Value {
    let thread = json!({ "type": "string", "description": "bb thread id" });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
        })
    };
    json!([
        tool(
            "bb_threads",
            "List bb threads of the profiles this instance may use.",
            json!({
                "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                "recent_hours": { "type": "integer", "minimum": 1, "maximum": 168 },
            }),
            &[]
        ),
        tool(
            "bb_thread_start",
            "Start a visible bb thread in a project; the default project comes from the workspace.",
            json!({
                "prompt": { "type": "string" },
                "title": { "type": "string" },
                "project": { "type": "string", "description": "project name or id" },
                "provider": { "type": "string" },
                "model": { "type": "string" },
                "reasoning_level": { "type": "string" },
            }),
            &["prompt"]
        ),
        tool(
            "bb_thread_status",
            "Status of one bb thread.",
            json!({ "thread_id": thread }),
            &["thread_id"]
        ),
        tool(
            "bb_thread_send",
            "Send a message to a bb thread started by this instance.",
            json!({
                "thread_id": thread,
                "text": { "type": "string" },
            }),
            &["thread_id", "text"]
        ),
        tool(
            "bb_thread_result",
            "Result of the latest turn after a sequence cursor.",
            json!({
                "thread_id": thread,
                "after_seq": { "type": "integer", "minimum": 0 },
            }),
            &["thread_id"]
        ),
        tool(
            "bb_thread_stop",
            "Stop a bb thread started by this instance.",
            json!({ "thread_id": thread }),
            &["thread_id"]
        ),
    ])
}

pub fn authorized(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|given| {
            given.len() == token.len()
                && given
                    .bytes()
                    .zip(token.bytes())
                    .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                    == 0
        })
}

async fn handle(
    State(tools): State<Arc<BbTools>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !authorized(&headers, &tools.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(&Value::Null, -32700, "parse error");
    };
    let id = request["id"].clone();
    if id.is_null() {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "agent-host-bb", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            let args = &request["params"]["arguments"];
            match tools.call_tool(name, args).await {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "isError": false,
                }),
                Err(error) => json!({
                    "content": [{ "type": "text", "text": error }],
                    "isError": true,
                }),
            }
        }
        _ => return rpc_error(&id, -32601, "method not found"),
    };
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

pub fn rpc_error(id: &Value, code: i64, message: &str) -> Response {
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
        .into_response()
}
