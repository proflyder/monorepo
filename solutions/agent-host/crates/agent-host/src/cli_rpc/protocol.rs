use serde_json::{Value, json};

use crate::policy::ChannelPolicy;
use crate::process::classify;
use crate::runner::{Event, FailureKind, Usage};

#[derive(Debug, PartialEq)]
pub enum Incoming {
    Response {
        id: u64,
        result: Result<Value, String>,
    },
    ServerRequest {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Other,
}

#[must_use]
pub fn parse(line: &str) -> Incoming {
    let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
        return Incoming::Other;
    };
    let method = value["method"].as_str().map(str::to_owned);
    match (value.get("id"), method) {
        (Some(id), Some(method)) => Incoming::ServerRequest {
            id: id.clone(),
            method,
            params: value["params"].clone(),
        },
        (None, Some(method)) => Incoming::Notification {
            method,
            params: value["params"].clone(),
        },
        (Some(id), None) => id
            .as_u64()
            .map_or(Incoming::Other, |id| Incoming::Response {
                id,
                result: value.get("error").map_or_else(
                    || Ok(value["result"].clone()),
                    |error| {
                        Err(error["message"]
                            .as_str()
                            .unwrap_or("request failed")
                            .to_owned())
                    },
                ),
            }),
        (None, None) => Incoming::Other,
    }
}

#[must_use]
pub fn canonical_tool_name(item: &Value) -> Option<String> {
    match item["type"].as_str()? {
        "mcpToolCall" => Some(format!(
            "mcp__{}__{}",
            item["server"].as_str().unwrap_or_default(),
            item["tool"].as_str().unwrap_or_default()
        )),
        "commandExecution" => Some("shell".to_owned()),
        "fileChange" => Some("edit".to_owned()),
        "webSearch" => Some("web_search".to_owned()),
        _ => None,
    }
}

fn approval_tool_name(method: &str, params: &Value) -> String {
    if method.contains("commandExecution") {
        "shell".to_owned()
    } else if method.contains("fileChange") {
        "edit".to_owned()
    } else if let Some(name) = canonical_tool_name(&params["item"]) {
        name
    } else {
        params["toolName"].as_str().unwrap_or("unknown").to_owned()
    }
}

#[must_use]
pub fn approval(
    method: &str,
    params: &Value,
    id: &Value,
    policy: &ChannelPolicy,
) -> (String, Option<String>) {
    if !method.ends_with("requestApproval") {
        let reply = json!({ "id": id, "error": { "code": -32601, "message": "method not supported by host" } });
        return (reply.to_string(), None);
    }
    let name = approval_tool_name(method, params);
    if policy.allows(&name) {
        (
            json!({ "id": id, "result": { "decision": "accept" } }).to_string(),
            None,
        )
    } else {
        (
            json!({ "id": id, "result": { "decision": "decline" } }).to_string(),
            Some(name),
        )
    }
}

#[derive(Default)]
pub struct TurnTracker {
    text: String,
    usage: Option<Usage>,
}

impl TurnTracker {
    pub fn feed(&mut self, incoming: &Incoming) -> Vec<Event> {
        let Incoming::Notification { method, params } = incoming else {
            return Vec::new();
        };
        match method.as_str() {
            "item/agentMessage/delta" => {
                let delta = params["delta"].as_str().unwrap_or_default();
                if delta.is_empty() {
                    return Vec::new();
                }
                self.text.push_str(delta);
                vec![Event::TextDelta {
                    text: delta.to_owned(),
                }]
            }
            "item/started" => canonical_tool_name(&params["item"])
                .map(|name| Event::ToolStarted {
                    id: item_id(params),
                    name,
                })
                .into_iter()
                .collect(),
            "item/completed" => {
                let item = &params["item"];
                if item["type"] == "agentMessage" {
                    if let Some(text) = item["text"].as_str() {
                        text.clone_into(&mut self.text);
                    }
                    return Vec::new();
                }
                canonical_tool_name(item)
                    .map(|name| Event::ToolCompleted {
                        id: item_id(params),
                        name,
                        ok: matches!(item["status"].as_str(), Some("completed") | None),
                    })
                    .into_iter()
                    .collect()
            }
            "thread/tokenUsage/updated" => {
                let counters = if params["tokenUsage"]["last"].is_object() {
                    &params["tokenUsage"]["last"]
                } else {
                    &params["tokenUsage"]
                };
                let count = |key: &str| counters[key].as_u64().unwrap_or(0);
                self.usage = Some(Usage {
                    input_tokens: count("inputTokens"),
                    output_tokens: count("outputTokens"),
                    cache_read_tokens: count("cachedInputTokens"),
                    cache_write_tokens: 0,
                    cost_usd: None,
                    duration_ms: None,
                });
                Vec::new()
            }
            "error" if params["willRetry"].as_bool() != Some(true) => {
                let message = params["error"]["message"]
                    .as_str()
                    .unwrap_or("agent error")
                    .to_owned();
                vec![Event::failed(classify(&message), message)]
            }
            "turn/completed" => {
                let turn = &params["turn"];
                match turn["status"].as_str() {
                    Some("interrupted") => {
                        vec![Event::failed(FailureKind::Cancelled, "turn cancelled")]
                    }
                    Some("failed") => {
                        let message = turn["error"]["message"]
                            .as_str()
                            .unwrap_or("turn failed")
                            .to_owned();
                        vec![Event::failed(classify(&message), message)]
                    }
                    _ => vec![Event::Completed {
                        text: std::mem::take(&mut self.text),
                        usage: self.usage.take(),
                    }],
                }
            }
            _ => Vec::new(),
        }
    }
}

fn item_id(params: &Value) -> String {
    params["item"]["id"].as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(lines: &[&str]) -> Vec<Event> {
        let mut tracker = TurnTracker::default();
        lines
            .iter()
            .flat_map(|line| tracker.feed(&parse(line)))
            .collect()
    }

    #[test]
    fn parses_message_kinds() {
        assert_eq!(
            parse("{\"id\":3,\"result\":{\"ok\":true}}"),
            Incoming::Response {
                id: 3,
                result: Ok(json!({"ok": true}))
            }
        );
        assert_eq!(
            parse("{\"id\":4,\"error\":{\"message\":\"nope\"}}"),
            Incoming::Response {
                id: 4,
                result: Err("nope".into())
            }
        );
        assert!(matches!(
            parse("{\"id\":\"s\",\"method\":\"x/requestApproval\",\"params\":{}}"),
            Incoming::ServerRequest { .. }
        ));
        assert!(matches!(
            parse("{\"method\":\"turn/started\",\"params\":{}}"),
            Incoming::Notification { .. }
        ));
        assert_eq!(parse("garbage"), Incoming::Other);
    }

    #[test]
    fn turn_events_map_to_runner_events() {
        let events = feed(&[
            "{\"method\":\"item/agentMessage/delta\",\"params\":{\"delta\":\"Hi\"}}",
            "{\"method\":\"item/started\",\"params\":{\"item\":{\"id\":\"i1\",\"type\":\"mcpToolCall\",\"server\":\"home\",\"tool\":\"state\"}}}",
            "{\"method\":\"item/completed\",\"params\":{\"item\":{\"id\":\"i1\",\"type\":\"mcpToolCall\",\"server\":\"home\",\"tool\":\"state\",\"status\":\"failed\"}}}",
            "{\"method\":\"item/completed\",\"params\":{\"item\":{\"type\":\"agentMessage\",\"text\":\"Hi there\"}}}",
            "{\"method\":\"thread/tokenUsage/updated\",\"params\":{\"tokenUsage\":{\"last\":{\"inputTokens\":5,\"outputTokens\":2,\"cachedInputTokens\":1}}}}",
            "{\"method\":\"turn/completed\",\"params\":{\"turn\":{\"id\":\"t\",\"status\":\"completed\"}}}",
        ]);
        assert_eq!(events[0], Event::TextDelta { text: "Hi".into() });
        assert_eq!(
            events[1],
            Event::ToolStarted {
                id: "i1".into(),
                name: "mcp__home__state".into()
            }
        );
        assert_eq!(
            events[2],
            Event::ToolCompleted {
                id: "i1".into(),
                name: "mcp__home__state".into(),
                ok: false
            }
        );
        let Event::Completed { text, usage } = &events[3] else {
            panic!("{events:?}")
        };
        assert_eq!(text, "Hi there");
        assert_eq!(usage.as_ref().map(|usage| usage.input_tokens), Some(5));
    }

    #[test]
    fn failed_turns_are_classified() {
        let events = feed(&[
            "{\"method\":\"turn/completed\",\"params\":{\"turn\":{\"status\":\"failed\",\"error\":{\"message\":\"usage limit reached\"}}}}",
        ]);
        assert_eq!(
            events,
            vec![Event::failed(
                FailureKind::RateLimited,
                "usage limit reached"
            )]
        );
    }

    #[test]
    fn approvals_follow_channel_policy() {
        let policy = ChannelPolicy {
            allow: vec!["mcp__home__*".into()],
            deny: vec![],
            mcp_servers: vec![],
        };
        let (reply, denied) = approval(
            "item/commandExecution/requestApproval",
            &json!({}),
            &json!(7),
            &policy,
        );
        assert!(reply.contains("decline"));
        assert_eq!(denied.as_deref(), Some("shell"));
        let item = json!({ "item": { "type": "mcpToolCall", "server": "home", "tool": "state" } });
        let (reply, denied) = approval(
            "item/mcpToolCall/requestApproval",
            &item,
            &json!(8),
            &policy,
        );
        assert!(reply.contains("accept"));
        assert_eq!(denied, None);
        let (reply, _) = approval("account/login", &json!({}), &json!(9), &policy);
        assert!(reply.contains("-32601"));
    }
}
