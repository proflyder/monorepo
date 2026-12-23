use std::collections::HashMap;

use serde_json::Value;

use crate::process::classify;
use crate::runner::{Event, FailureKind, McpAuth, Usage};

#[derive(Default)]
pub struct StreamParser {
    pub initialized: bool,
    pub native_session: Option<String>,
    saw_partial_text: bool,
    tools: HashMap<String, String>,
    context: Option<std::num::NonZeroU64>,
    failure: Option<FailureKind>,
}

impl StreamParser {
    pub fn feed(&mut self, line: &str) -> Vec<Event> {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            return Vec::new();
        };
        if let Some(session) = value.get("session_id").and_then(Value::as_str) {
            self.native_session = Some(session.to_owned());
        }
        match value.get("type").and_then(Value::as_str) {
            Some("system") => {
                if value.get("subtype").and_then(Value::as_str) != Some("init") {
                    return Vec::new();
                }
                self.initialized = true;
                let mut events = mcp_statuses(&value);
                if let Some(tools) = value["tools"].as_array() {
                    events.push(Event::ToolsReported {
                        tools: tools
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect(),
                    });
                }
                events
            }
            Some("stream_event") => self.partial(&value),
            Some("assistant") => self.assistant(&value),
            Some("user") => self.tool_results(&value),
            Some("result") => {
                self.initialized = true;
                self.result(&value)
            }
            _ => Vec::new(),
        }
    }

    fn partial(&mut self, value: &Value) -> Vec<Event> {
        let event = &value["event"];
        if event["type"] == "content_block_delta"
            && event["delta"]["type"] == "text_delta"
            && let Some(text) = event["delta"]["text"].as_str()
        {
            {
                self.saw_partial_text = true;
                return vec![Event::TextDelta {
                    text: text.to_owned(),
                }];
            }
        }
        Vec::new()
    }

    fn assistant(&mut self, value: &Value) -> Vec<Event> {
        let mut events = Vec::new();
        if value["parent_tool_use_id"].is_null() {
            self.context = context_tokens(&value["message"]["usage"]).or(self.context);
            self.failure = value["error"].as_str().and_then(reported_failure);
        }
        for block in content(value) {
            match block["type"].as_str() {
                Some("text") if !self.saw_partial_text => {
                    if let Some(text) = block["text"].as_str().filter(|text| !text.is_empty()) {
                        events.push(Event::TextDelta {
                            text: text.to_owned(),
                        });
                    }
                }
                Some("tool_use") => {
                    let id = block["id"].as_str().unwrap_or_default().to_owned();
                    let name = block["name"].as_str().unwrap_or_default().to_owned();
                    self.tools.insert(id.clone(), name.clone());
                    events.push(Event::ToolStarted { id, name });
                }
                _ => {}
            }
        }
        events
    }

    fn tool_results(&mut self, value: &Value) -> Vec<Event> {
        content(value)
            .filter(|block| block["type"] == "tool_result")
            .map(|block| {
                let id = block["tool_use_id"].as_str().unwrap_or_default().to_owned();
                let name = self.tools.remove(&id).unwrap_or_default();
                let ok = !block["is_error"].as_bool().unwrap_or(false);
                Event::ToolCompleted { id, name, ok }
            })
            .collect()
    }

    fn result(&mut self, value: &Value) -> Vec<Event> {
        let mut events: Vec<Event> = value["permission_denials"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|denial| denial["tool_name"].as_str())
            .map(|name| Event::ToolDenied {
                name: name.to_owned(),
            })
            .collect();
        let text = value["result"].as_str().unwrap_or_default().to_owned();
        let subtype = value["subtype"].as_str().unwrap_or("success");
        let is_error = value["is_error"].as_bool().unwrap_or(false) || subtype != "success";
        if is_error {
            let message = if text.is_empty() {
                value["errors"]
                    .as_array()
                    .and_then(|errors| errors.first())
                    .and_then(Value::as_str)
                    .unwrap_or(subtype)
                    .to_owned()
            } else {
                text
            };
            let kind = self.failure.unwrap_or_else(|| classify(&message));
            events.push(Event::failed(kind, message));
        } else {
            events.push(Event::Completed {
                text,
                usage: Some(Usage {
                    context: self.context,
                    ..usage(value)
                }),
            });
        }
        events
    }
}

fn content(value: &Value) -> impl Iterator<Item = &Value> {
    value["message"]["content"]
        .as_array()
        .map(|blocks| blocks.iter())
        .into_iter()
        .flatten()
}

fn context_tokens(usage: &Value) -> Option<std::num::NonZeroU64> {
    let counters = [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ];
    std::num::NonZeroU64::new(counters.iter().filter_map(|key| usage[*key].as_u64()).sum())
}

fn reported_failure(error: &str) -> Option<FailureKind> {
    match error {
        "authentication_failed" => Some(FailureKind::Auth),
        "rate_limit" => Some(FailureKind::RateLimited),
        "billing_error" | "invalid_request" | "server_error" => Some(FailureKind::Agent),
        _ => None,
    }
}

fn usage(value: &Value) -> Usage {
    let counters = &value["usage"];
    let count = |key: &str| counters[key].as_u64().unwrap_or(0);
    let main_model = busiest_model(value);
    Usage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_read_tokens: count("cache_read_input_tokens"),
        cache_write_tokens: count("cache_creation_input_tokens"),
        cost_usd: value["total_cost_usd"].as_f64(),
        duration_ms: value["duration_ms"].as_u64(),
        context_window: main_model
            .and_then(|(_, counters)| counters["contextWindow"].as_u64())
            .and_then(std::num::NonZeroU64::new),
        model: main_model.map(|(name, _)| name.as_str().into()),
        context: None,
    }
}

fn busiest_model(value: &Value) -> Option<(&String, &Value)> {
    let prompt_tokens = |counters: &Value| {
        [
            "inputTokens",
            "cacheReadInputTokens",
            "cacheCreationInputTokens",
        ]
        .iter()
        .filter_map(|key| counters[*key].as_u64())
        .sum::<u64>()
    };
    value["modelUsage"]
        .as_object()?
        .iter()
        .max_by_key(|(_, counters)| prompt_tokens(counters))
}

fn mcp_statuses(init: &Value) -> Vec<Event> {
    init["mcp_servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|server| {
            let name = server["name"].as_str()?;
            let status = match server["status"].as_str()? {
                "connected" => McpAuth::Connected,
                "needs-auth" | "needs_auth" => McpAuth::NeedsAuth,
                "failed" => McpAuth::Failed,
                _ => return None,
            };
            Some(Event::McpStatus {
                server: name.to_owned(),
                status,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_reports_mcp_server_status() {
        let (parser, events) = feed_all(
            "{\"type\":\"system\",\"subtype\":\"init\",\"mcp_servers\":[{\"name\":\"home\",\"status\":\"connected\"},{\"name\":\"notes\",\"status\":\"needs-auth\"},{\"name\":\"music\",\"status\":\"failed\"},{\"name\":\"infra\",\"status\":\"pending\"}]}\n",
        );
        assert!(parser.initialized);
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
    fn the_context_is_the_last_main_loop_request() {
        let (_, events) = feed_all(concat!(
            "{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"message\":{\"content\":[],\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":30000}}}\n",
            "{\"type\":\"assistant\",\"parent_tool_use_id\":\"t1\",\"message\":{\"content\":[],\"usage\":{\"input_tokens\":7}}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[],\"usage\":{\"input_tokens\":20,\"cache_read_input_tokens\":30500}}}\n",
            "{\"type\":\"assistant\",\"parent_tool_use_id\":\"t1\",\"message\":{\"content\":[],\"usage\":{\"input_tokens\":7}}}\n",
            "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\",\"usage\":{\"input_tokens\":37,\"cache_read_input_tokens\":60500}}\n",
        ));
        let Some(Event::Completed {
            usage: Some(usage), ..
        }) = events.last()
        else {
            panic!("{events:?}")
        };
        assert_eq!(usage.context_tokens(), 30_520);
        assert_eq!(usage.cache_read_tokens, 60_500);
    }

    #[test]
    fn the_reported_error_wins_over_the_text() {
        let failed = |error: &str, text: &str| {
            let (_, events) = feed_all(&format!(
                "{{\"type\":\"assistant\",\"error\":\"{error}\",\"message\":{{\"content\":[]}}}}\n{{\"type\":\"result\",\"is_error\":true,\"result\":\"{text}\"}}\n"
            ));
            events.last().cloned()
        };
        assert_eq!(
            failed("server_error", "API key 401"),
            Some(Event::failed(FailureKind::Agent, "API key 401"))
        );
        assert_eq!(
            failed("authentication_failed", "no"),
            Some(Event::failed(FailureKind::Auth, "no"))
        );
    }

    fn feed_all(lines: &str) -> (StreamParser, Vec<Event>) {
        let mut parser = StreamParser::default();
        let events = lines.lines().flat_map(|line| parser.feed(line)).collect();
        (parser, events)
    }

    #[test]
    fn init_reports_the_tool_list() {
        let (_, events) = feed_all(
            "{\"type\":\"system\",\"subtype\":\"init\",\"tools\":[\"Read\",\"mcp__home__state\"]}\n",
        );
        assert_eq!(
            events,
            [Event::ToolsReported {
                tools: vec!["Read".into(), "mcp__home__state".into()]
            }]
        );
    }

    #[test]
    fn partial_deltas_suppress_the_full_assistant_text() {
        let (parser, events) = feed_all(concat!(
            "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s1\"}\n",
            "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}}\n",
            "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Hello\"}]}}\n",
            "not json\n",
            "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Hello\",\"duration_ms\":12,\"total_cost_usd\":0.5,",
            "\"usage\":{\"input_tokens\":3,\"output_tokens\":2,\"cache_read_input_tokens\":7,\"cache_creation_input_tokens\":1},",
            "\"modelUsage\":{\"small-model\":{\"inputTokens\":1,\"contextWindow\":100000},\"main-model\":{\"inputTokens\":3,\"cacheReadInputTokens\":7,\"contextWindow\":400000}}}\n",
        ));
        assert!(parser.initialized);
        assert_eq!(parser.native_session.as_deref(), Some("s1"));
        assert_eq!(
            events,
            vec![
                Event::TextDelta { text: "Hel".into() },
                Event::TextDelta { text: "lo".into() },
                Event::Completed {
                    text: "Hello".into(),
                    usage: Some(Usage {
                        input_tokens: 3,
                        output_tokens: 2,
                        cache_read_tokens: 7,
                        cache_write_tokens: 1,
                        cost_usd: Some(0.5),
                        duration_ms: Some(12),
                        context_window: std::num::NonZeroU64::new(400_000),
                        model: Some("main-model".into()),
                        context: None,
                    }),
                },
            ]
        );
    }

    #[test]
    fn tools_and_denials() {
        let (_, events) = feed_all(concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"mcp__home__state\"}]}}\n",
            "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"t1\",\"is_error\":true}]}}\n",
            "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"no\",\"permission_denials\":[{\"tool_name\":\"shell\"}]}\n",
        ));
        assert_eq!(
            events[0],
            Event::ToolStarted {
                id: "t1".into(),
                name: "mcp__home__state".into()
            }
        );
        assert_eq!(
            events[1],
            Event::ToolCompleted {
                id: "t1".into(),
                name: "mcp__home__state".into(),
                ok: false
            }
        );
        assert_eq!(
            events[2],
            Event::ToolDenied {
                name: "shell".into()
            }
        );
        assert!(matches!(events[3], Event::Completed { .. }));
    }

    #[test]
    fn error_results_are_classified() {
        let (_, events) = feed_all(
            "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"result\":\"You've hit your usage limit\"}",
        );
        assert_eq!(
            events,
            vec![Event::failed(
                FailureKind::RateLimited,
                "You've hit your usage limit"
            )]
        );
        let (_, events) =
            feed_all("{\"type\":\"result\",\"subtype\":\"error_max_turns\",\"is_error\":true}");
        assert_eq!(
            events,
            vec![Event::failed(FailureKind::Agent, "error_max_turns")]
        );
    }
}
