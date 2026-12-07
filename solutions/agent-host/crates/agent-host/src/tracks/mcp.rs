use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};

use super::Tracks;
use super::store::{TrackStatus, Upsert};
use crate::bb_tools::{PROTOCOL_VERSION, authorized, rpc_error};
use crate::watch::{Link, Reply};

#[must_use]
pub fn tool_list() -> Value {
    let id = json!({ "type": "string", "description": "track id such as t3" });
    let link = json!({
        "type": "object",
        "properties": { "label": { "type": "string" }, "url": { "type": "string" } },
        "required": ["url"],
    });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
        })
    };
    json!([
        tool(
            "track_list",
            "List the owner's tracks: long-running topics that wait for the owner, wait for others or are in progress.",
            json!({ "include_done": { "type": "boolean" } }),
            &[]
        ),
        tool(
            "track_upsert",
            "Create a track (title required) or update one by id; without an id an open track with the same source key or link (Slack thread, Jira issue, GitHub PR or issue) is updated instead and the result says existing: true. Lists replace links; sources are added. A reply is only a proposal: the owner sends it with a button.",
            json!({
                "id": id,
                "title": { "type": "string" },
                "status": { "type": "string", "enum": ["waiting_me", "waiting_others", "in_progress", "done"] },
                "next_step": { "type": "string" },
                "links": { "type": "array", "items": link },
                "sources": { "type": "array", "items": { "type": "string" }, "description": "stable keys of the external items behind the track" },
                "note": { "type": "string", "description": "history entry" },
                "reply": {
                    "type": ["object", "null"],
                    "properties": { "target": { "type": "string" }, "label": { "type": "string", "description": "short human place name without ids or timestamps, e.g. DM, #channel, thread in #channel" }, "draft": { "type": "string" } },
                    "required": ["target", "draft"],
                },
            }),
            &[]
        ),
        tool(
            "track_note",
            "Add a timestamped note to a track's history.",
            json!({ "id": id, "note": { "type": "string" } }),
            &["id", "note"]
        ),
        tool(
            "track_close",
            "Close a track when the owner's participation has ended.",
            json!({ "id": id, "note": { "type": "string" } }),
            &["id"]
        ),
    ])
}

fn text(args: &Value, key: &str) -> Option<String> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub fn upsert_request(args: &Value) -> Result<Upsert, String> {
    let status = match text(args, "status") {
        Some(raw) => Some(TrackStatus::parse(&raw).ok_or_else(|| format!("unknown status {raw}"))?),
        None => None,
    };
    let links = match &args["links"] {
        Value::Null => None,
        raw => Some(
            serde_json::from_value::<Vec<Link>>(raw.clone())
                .map_err(|_| "links must be a list of {label, url}".to_owned())?,
        ),
    };
    let sources = match &args["sources"] {
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Value::String(single) => vec![single.clone()],
        _ => Vec::new(),
    };
    let reply = match args.get("reply") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(raw) => Some(Some(
            serde_json::from_value::<Reply>(raw.clone())
                .map_err(|_| "reply must be {target, label?, draft}".to_owned())?,
        )),
    };
    Ok(Upsert {
        id: text(args, "id"),
        title: text(args, "title"),
        status,
        next_step: args["next_step"].as_str().map(str::to_owned),
        links,
        sources,
        note: text(args, "note"),
        reply,
    })
}

impl Tracks {
    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        let result = self.apply_tool(name, args).await;
        if result.is_ok() && name != "track_list" {
            self.publish_header();
        }
        result
    }

    async fn apply_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        let now = (self.clock)();
        let id = || text(args, "id").ok_or_else(|| "id is required".to_owned());
        match name {
            "track_list" => {
                let tracks = self
                    .store
                    .list(args["include_done"].as_bool().unwrap_or(false))
                    .map_err(|error| error.to_string())?;
                Ok(json!({ "tracks": tracks }))
            }
            "track_upsert" => {
                let upserted = self
                    .store
                    .upsert(upsert_request(args)?, now)
                    .map_err(|error| error.to_string())?;
                if upserted.reply_proposed {
                    self.show(&upserted.track, None).await;
                }
                Ok(json!({
                    "track": upserted.track,
                    "created": upserted.created,
                    "existing": !upserted.created,
                }))
            }
            "track_note" => {
                let note = text(args, "note").ok_or("note is required")?;
                let track = self
                    .store
                    .note(&id()?, &note, now)
                    .map_err(|error| error.to_string())?;
                Ok(json!({ "track": track }))
            }
            "track_close" => {
                let track = self
                    .store
                    .close(&id()?, text(args, "note").as_deref(), now)
                    .map_err(|error| error.to_string())?;
                Ok(json!({ "track": track }))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    pub fn router(self: Arc<Self>) -> Router {
        Router::new().route("/mcp", post(handle)).with_state(self)
    }
}

async fn handle(
    State(tracks): State<Arc<Tracks>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !authorized(&headers, &tracks.token) {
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
            "serverInfo": { "name": "agent-host-tracks", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            let args = &request["params"]["arguments"];
            match tracks.call_tool(name, args).await {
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
