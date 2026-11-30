use std::collections::BTreeMap;
use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use super::{RunError, Watches, text};
use crate::bb_tools::{PROTOCOL_VERSION, authorized, rpc_error};
use crate::config::{InstanceConfig, McpServer};

pub const SERVER: &str = "watches";
pub const TOKEN_ENV: &str = "AGENT_HOST_WATCHES_MCP_TOKEN";
pub const TOOL_PATTERN: &str = "mcp__watches__*";
pub const RUN_TOOL: &str = "mcp__watches__watch_run";
pub const PATH: &str = "/mcp/watches";

#[must_use]
pub fn enabled(config: &InstanceConfig) -> bool {
    !config.watches.is_empty() && config.api.is_some()
}

#[must_use]
pub fn local_url(listen: &str) -> String {
    let port = listen.rsplit_once(':').map_or(listen, |(_, port)| port);
    format!("http://127.0.0.1:{port}{PATH}")
}

pub fn register(config: &mut InstanceConfig, token: &str) {
    if !enabled(config) {
        return;
    }
    let Some(api) = &config.api else {
        return;
    };
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        format!("Bearer ${{{TOKEN_ENV}}}"),
    );
    let url = local_url(&api.listen);
    config.mcp_servers.insert(
        SERVER.to_owned(),
        McpServer {
            url,
            token_env: None,
            headers,
            builtin: true,
            description: Some("run the owner's scheduled watches now".to_owned()),
            login: None,
        },
    );
    if let Some(process) = config.process_mut() {
        process
            .secret_env
            .0
            .insert(TOKEN_ENV.to_owned(), token.to_owned());
    }
}

#[must_use]
pub fn tool_list() -> Value {
    json!([
        {
            "name": "watch_list",
            "description": "List the owner's scheduled watches (digests, monitors) with id, title, next_run, running, last_run and last_error.",
            "inputSchema": { "type": "object", "properties": {}, "required": [] },
        },
        {
            "name": "watch_run",
            "description": "Run a watch now through its normal pipeline. Use it whenever the owner asks for a watch's result (for example a digest) instead of composing one yourself. Results arrive as cards in the watch's session; do not repeat them.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string", "description": "watch id from watch_list" } },
                "required": ["id"],
            },
        },
    ])
}

impl Watches {
    pub fn call_tool(self: &Arc<Self>, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "watch_list" => Ok(json!({ "watches": self.statuses() })),
            "watch_run" => {
                let id = args["id"].as_str().map(str::trim).unwrap_or_default();
                if id.is_empty() {
                    return Err("id is required".to_owned());
                }
                let started = self.start_run(id, self.post_summary(id));
                match started {
                    Ok(()) => Ok(
                        json!({ "status": "started", "id": id, "session": self.config(id).map(|watch| watch.session()) }),
                    ),
                    Err(RunError::Busy) => Ok(json!({ "status": "busy", "id": id })),
                    Err(RunError::Unknown) => Err(super::fill(text::UNKNOWN_TEXT, &[("id", id)])),
                }
            }
            other => Err(format!("unknown tool {other}")),
        }
    }
}

pub fn handle(watches: Option<Arc<Watches>>, headers: &HeaderMap, body: &[u8]) -> Response {
    let Some(watches) = watches else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(token) = watches.tool_token() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !authorized(headers, &token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(request) = serde_json::from_slice::<Value>(body) else {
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
            "serverInfo": { "name": "agent-host-watches", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            match watches.call_tool(name, &request["params"]["arguments"]) {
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
