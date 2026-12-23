use serde_json::{Value, json};

use crate::policy::ChannelPolicy;
use crate::process::classify;
use crate::runner::{Event, FailureKind, McpAuth, Usage};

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
        "dynamicToolCall" => Some(item["tool"].as_str().unwrap_or("dynamic").to_owned()),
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

pub const PERMISSIONS_APPROVAL: &str = "item/permissions/requestApproval";
pub const ELICITATION_REQUEST: &str = "mcpServer/elicitation/request";
pub const USER_INPUT_REQUEST: &str = "item/tool/requestUserInput";
const LEGACY_EXEC_APPROVAL: &str = "execCommandApproval";
const LEGACY_PATCH_APPROVAL: &str = "applyPatchApproval";
const ERROR_INFO: &str = "codexErrorInfo";
const DENIAL_REASON: &str = "not allowed by the channel policy";

#[must_use]
pub fn approval(
    method: &str,
    params: &Value,
    id: &Value,
    policy: &ChannelPolicy,
) -> (String, Option<String>) {
    let reply = |result: Value| json!({ "id": id, "result": result }).to_string();
    match method {
        ELICITATION_REQUEST => {
            let server = params["serverName"].as_str().unwrap_or_default();
            let allowed = policy.mcp_servers.iter().any(|name| name == server);
            let action = if allowed { "accept" } else { "decline" };
            (
                reply(json!({ "action": action, "content": null, "_meta": null })),
                (!allowed).then(|| format!("mcp__{server}")),
            )
        }
        PERMISSIONS_APPROVAL => (
            reply(json!({ "permissions": {}, "scope": "turn" })),
            Some("permissions".to_owned()),
        ),
        USER_INPUT_REQUEST => (reply(json!({ "answers": {} })), None),
        LEGACY_EXEC_APPROVAL | LEGACY_PATCH_APPROVAL => {
            let name = if method == LEGACY_EXEC_APPROVAL {
                "shell"
            } else {
                "edit"
            };
            if policy.allows(name) {
                (reply(json!({ "decision": "approved" })), None)
            } else {
                (
                    reply(json!({ "decision": { "denied": { "rejection": DENIAL_REASON } } })),
                    Some(name.to_owned()),
                )
            }
        }
        _ if method.ends_with("requestApproval") => {
            let name = approval_tool_name(method, params);
            if policy.allows(&name) {
                (reply(json!({ "decision": "accept" })), None)
            } else {
                (reply(json!({ "decision": "decline" })), Some(name))
            }
        }
        _ => {
            let error = json!({ "id": id, "error": { "code": -32601, "message": format!("Unsupported method: {method}") } });
            (error.to_string(), None)
        }
    }
}

#[must_use]
pub fn ends_compaction(method: &str, params: &Value) -> bool {
    method == "thread/compacted"
        || (method == "item/completed" && params["item"]["type"] == "contextCompaction")
}

#[must_use]
pub fn model_ids(listed: &Value) -> Vec<(String, String)> {
    listed["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["hidden"].as_bool() != Some(true))
        .filter_map(|model| {
            let id = model["id"].as_str().or_else(|| model["model"].as_str())?;
            let label = model["displayName"].as_str().unwrap_or(id);
            Some((id.to_owned(), label.to_owned()))
        })
        .collect()
}

#[must_use]
pub fn limit_lines(snapshot: &Value, now: std::time::SystemTime) -> Vec<String> {
    let now = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = &snapshot[*key];
            let used = window["usedPercent"].as_i64()?;
            let span = window["windowDurationMins"]
                .as_i64()
                .map_or_else(String::new, |minutes| {
                    format!(" за {}", minutes_text(minutes))
                });
            let reset = window["resetsAt"].as_u64().map_or_else(String::new, |at| {
                format!(
                    ", сброс через {}",
                    minutes_text(i64::try_from(at.saturating_sub(now) / 60).unwrap_or_default())
                )
            });
            Some(format!("Лимит{span}: {used}%{reset}"))
        })
        .collect()
}

fn minutes_text(minutes: i64) -> String {
    match minutes {
        minutes if minutes >= 1440 && minutes % 1440 == 0 => format!("{} дн", minutes / 1440),
        minutes if minutes >= 60 => {
            format!("{} ч {} мин", minutes / 60, minutes % 60).replace(" 0 мин", "")
        }
        minutes => format!("{minutes} мин"),
    }
}

#[must_use]
pub fn thread_id(result: &Value) -> Option<String> {
    [
        &result["thread"]["id"],
        &result["thread"]["sessionId"],
        &result["sessionId"],
        &result["threadId"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .map(str::to_owned)
}

#[must_use]
pub fn belongs_to(params: &Value, thread: &str) -> bool {
    let observed = params["threadId"]
        .as_str()
        .or_else(|| params["turn"]["threadId"].as_str())
        .or_else(|| params["item"]["threadId"].as_str());
    observed.is_none_or(|observed| observed == thread)
}

#[must_use]
pub fn of_turn(params: &Value, turn: &str) -> bool {
    let observed = params["turnId"]
        .as_str()
        .or_else(|| params["turn"]["id"].as_str());
    turn.is_empty() || observed.is_none_or(|observed| observed == turn)
}

fn failure_kind(error: &Value, message: &str) -> FailureKind {
    let info = &error[ERROR_INFO];
    let name = info
        .as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str));
    let status = info
        .as_object()
        .and_then(|fields| fields.values().next())
        .and_then(|detail| detail["httpStatusCode"].as_u64());
    match (name, status) {
        (Some("unauthorized"), _) | (_, Some(401)) => FailureKind::Auth,
        (Some("usageLimitExceeded"), _) | (_, Some(429)) => FailureKind::RateLimited,
        (None | Some("other"), _) => classify(message),
        _ => FailureKind::Agent,
    }
}

#[derive(Default)]
pub struct TurnTracker {
    text: String,
    usage: Option<Usage>,
    model: Option<Box<str>>,
}

impl TurnTracker {
    #[must_use]
    pub fn for_model(model: Option<String>) -> Self {
        Self {
            model: model.map(String::into_boxed_str),
            ..Self::default()
        }
    }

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
            "mcpServer/startupStatus/updated" => startup_status(params).into_iter().collect(),
            "thread/tokenUsage/updated" => {
                let counters = if params["tokenUsage"]["last"].is_object() {
                    &params["tokenUsage"]["last"]
                } else {
                    &params["tokenUsage"]
                };
                let count = |key: &str| counters[key].as_u64().unwrap_or(0);
                self.usage = Some(Usage {
                    input_tokens: count("inputTokens").saturating_sub(count("cachedInputTokens")),
                    output_tokens: count("outputTokens"),
                    cache_read_tokens: count("cachedInputTokens"),
                    cache_write_tokens: 0,
                    cost_usd: None,
                    duration_ms: None,
                    context: None,
                    context_window: params["tokenUsage"]["modelContextWindow"]
                        .as_u64()
                        .and_then(std::num::NonZeroU64::new),
                    model: self.model.clone(),
                });
                Vec::new()
            }
            "error" if params["willRetry"].as_bool() != Some(true) => {
                let message = params["error"]["message"]
                    .as_str()
                    .unwrap_or("agent error")
                    .to_owned();
                vec![Event::failed(
                    failure_kind(&params["error"], &message),
                    message,
                )]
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
                        vec![Event::failed(
                            failure_kind(&turn["error"], &message),
                            message,
                        )]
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

fn startup_status(params: &Value) -> Option<Event> {
    let server = params["name"].as_str()?.to_owned();
    let status = match (params["status"].as_str()?, params["failureReason"].as_str()) {
        ("ready", _) => McpAuth::Connected,
        ("failed", Some("reauthenticationRequired")) => McpAuth::NeedsAuth,
        ("failed", _) => McpAuth::Failed,
        _ => return None,
    };
    Some(Event::McpStatus { server, status })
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
    fn startup_status_reports_servers_that_need_a_new_sign_in() {
        let events = feed(&[
            "{\"method\":\"mcpServer/startupStatus/updated\",\"params\":{\"name\":\"home\",\"status\":\"ready\"}}",
            "{\"method\":\"mcpServer/startupStatus/updated\",\"params\":{\"name\":\"notes\",\"status\":\"failed\",\"failureReason\":\"reauthenticationRequired\"}}",
            "{\"method\":\"mcpServer/startupStatus/updated\",\"params\":{\"name\":\"music\",\"status\":\"failed\"}}",
            "{\"method\":\"mcpServer/startupStatus/updated\",\"params\":{\"name\":\"infra\",\"status\":\"starting\"}}",
        ]);
        let status = |server: &str, status| Event::McpStatus {
            server: server.into(),
            status,
        };
        assert_eq!(
            events,
            [
                status("home", McpAuth::Connected),
                status("notes", McpAuth::NeedsAuth),
                status("music", McpAuth::Failed),
            ]
        );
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
            "{\"method\":\"thread/tokenUsage/updated\",\"params\":{\"tokenUsage\":{\"last\":{\"inputTokens\":5,\"outputTokens\":2,\"cachedInputTokens\":1},\"modelContextWindow\":258000}}}",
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
        assert_eq!(
            usage.as_ref().map(|usage| (
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.context_window.map(std::num::NonZeroU64::get)
            )),
            Some((4, 1, Some(258_000)))
        );
    }

    #[test]
    fn structured_errors_win_over_the_text() {
        for (info, kind) in [
            ("\"unauthorized\"", FailureKind::Auth),
            ("\"usageLimitExceeded\"", FailureKind::RateLimited),
            ("\"serverOverloaded\"", FailureKind::Agent),
            (
                "{\"httpConnectionFailed\":{\"httpStatusCode\":403}}",
                FailureKind::Agent,
            ),
            (
                "{\"httpConnectionFailed\":{\"httpStatusCode\":401}}",
                FailureKind::Auth,
            ),
            ("\"other\"", FailureKind::Auth),
        ] {
            let events = feed(&[&format!(
                "{{\"method\":\"turn/completed\",\"params\":{{\"turn\":{{\"status\":\"failed\",\"error\":{{\"message\":\"bad API key\",\"codexErrorInfo\":{info}}}}}}}}}"
            )]);
            assert_eq!(events, vec![Event::failed(kind, "bad API key")], "{info}");
        }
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
        let (reply, denied) = approval(PERMISSIONS_APPROVAL, &json!({}), &json!(10), &policy);
        assert!(reply.contains("\"permissions\":{}"));
        assert_eq!(denied.as_deref(), Some("permissions"));
        let scoped = ChannelPolicy {
            mcp_servers: vec!["home".into()],
            ..policy
        };
        let (reply, denied) = approval(
            ELICITATION_REQUEST,
            &json!({ "serverName": "home" }),
            &json!(11),
            &scoped,
        );
        assert!(reply.contains("\"action\":\"accept\""));
        assert_eq!(denied, None);
        let (reply, denied) = approval(
            ELICITATION_REQUEST,
            &json!({ "serverName": "other" }),
            &json!(12),
            &scoped,
        );
        assert!(reply.contains("\"action\":\"decline\""));
        assert_eq!(denied.as_deref(), Some("mcp__other"));
    }

    #[test]
    fn legacy_approvals_use_review_decisions() {
        let policy = ChannelPolicy::default();
        let (reply, denied) = approval("execCommandApproval", &json!({}), &json!(1), &policy);
        assert!(reply.contains("\"denied\":{\"rejection\""), "{reply}");
        assert_eq!(denied.as_deref(), Some("shell"));
        let (reply, _) = approval(USER_INPUT_REQUEST, &json!({}), &json!(2), &policy);
        assert!(reply.contains("\"answers\":{}"));
    }

    #[test]
    fn thread_ids_and_scoping_follow_wire_variants() {
        assert_eq!(
            thread_id(&json!({ "thread": { "id": "a" } })).as_deref(),
            Some("a")
        );
        assert_eq!(
            thread_id(&json!({ "thread": { "sessionId": "b" } })).as_deref(),
            Some("b")
        );
        assert_eq!(thread_id(&json!({ "threadId": "c" })).as_deref(), Some("c"));
        assert_eq!(thread_id(&json!({})), None);
        assert!(belongs_to(&json!({ "threadId": "t" }), "t"));
        assert!(belongs_to(&json!({}), "t"));
        assert!(!belongs_to(&json!({ "turn": { "threadId": "x" } }), "t"));
    }

    #[test]
    fn usage_carries_the_turn_model_even_without_a_window() {
        let mut tracker = TurnTracker::for_model(Some("gpt-6.3-astra".into()));
        let events: Vec<Event> = [
            "{\"method\":\"thread/tokenUsage/updated\",\"params\":{\"threadId\":\"t\",\"turnId\":\"u\",\"tokenUsage\":{\"total\":{\"inputTokens\":9,\"cachedInputTokens\":4,\"outputTokens\":1,\"reasoningOutputTokens\":0,\"totalTokens\":10},\"last\":{\"inputTokens\":9,\"cachedInputTokens\":4,\"outputTokens\":1,\"reasoningOutputTokens\":0,\"totalTokens\":10},\"modelContextWindow\":null}}}",
            "{\"method\":\"turn/completed\",\"params\":{\"turn\":{\"id\":\"u\",\"status\":\"completed\"}}}",
        ]
        .iter()
        .flat_map(|line| tracker.feed(&parse(line)))
        .collect();
        let Some(Event::Completed {
            usage: Some(usage), ..
        }) = events.last()
        else {
            panic!("{events:?}")
        };
        assert_eq!(usage.context_tokens(), 9);
        assert_eq!(usage.context_window, None);
        assert_eq!(usage.model.as_deref(), Some("gpt-6.3-astra"));
    }
}
