use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{McpServer, SecretEnv};
use crate::mcp_catalog::{ToolCatalog, ToolInfo};
use crate::policy::ChannelPolicy;

const FETCH_LIMIT: Duration = Duration::from_secs(3);
const RETRY_AFTER: Duration = Duration::from_secs(60);
const MAX_ENUM_CHARS: usize = 60;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolHintsConfig {
    pub intro: String,
    pub call: String,
    #[serde(default = "default_server_chars")]
    pub server_chars: usize,
    #[serde(default)]
    pub servers: BTreeMap<String, Vec<String>>,
}

const fn default_server_chars() -> usize {
    3000
}

impl ToolHintsConfig {
    pub fn check(&self) -> Result<(), String> {
        for placeholder in ["{server}", "{tool}", "{args}"] {
            if !self.call.contains(placeholder) {
                return Err(format!("tool_hints.call needs {placeholder}"));
            }
        }
        if self.intro.trim().is_empty() || self.server_chars == 0 {
            return Err("tool_hints needs an intro and server_chars above zero".to_owned());
        }
        Ok(())
    }

    #[must_use]
    pub fn render(
        &self,
        policy: &ChannelPolicy,
        listed: &BTreeMap<String, Vec<ToolInfo>>,
    ) -> String {
        let blocks: Vec<String> = listed
            .iter()
            .map(|(server, tools)| self.server_block(policy, server, tools))
            .filter(|block| !block.is_empty())
            .collect();
        if blocks.is_empty() {
            return String::new();
        }
        format!("{}\n{}\n", self.intro.trim(), blocks.join("\n"))
    }

    fn server_block(&self, policy: &ChannelPolicy, server: &str, tools: &[ToolInfo]) -> String {
        let chosen = self.servers.get(server);
        let mut allowed: Vec<&ToolInfo> = tools
            .iter()
            .filter(|tool| policy.allows(&format!("mcp__{server}__{}", tool.name)))
            .filter(|tool| chosen.is_none_or(|names| names.contains(&tool.name)))
            .collect();
        allowed.sort_by(|left, right| left.name.cmp(&right.name));
        let mut block = String::new();
        for tool in allowed {
            let line = self
                .call
                .replace("{server}", server)
                .replace("{tool}", &tool.name)
                .replace("{args}", &arguments(&tool.input_schema));
            if block.chars().count() + line.chars().count() >= self.server_chars {
                break;
            }
            if !block.is_empty() {
                block.push('\n');
            }
            block.push_str(&line);
        }
        block
    }
}

fn arguments(schema: &Value) -> String {
    let Some(properties) = schema["properties"]
        .as_object()
        .filter(|properties| !properties.is_empty())
    else {
        return String::new();
    };
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut names: Vec<&String> = properties.keys().collect();
    names.sort_by_key(|name| (!required.contains(&name.as_str()), name.as_str()));
    let fields: Vec<String> = names
        .into_iter()
        .map(|name| {
            let mark = if required.contains(&name.as_str()) {
                ""
            } else {
                "?"
            };
            format!("{name}{mark}: {}", type_name(&properties[name]))
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

fn type_name(schema: &Value) -> String {
    if let Some(values) = schema["enum"].as_array() {
        let rendered = values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("|");
        if !rendered.is_empty() && rendered.chars().count() <= MAX_ENUM_CHARS {
            return rendered;
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            let mut names: Vec<String> = options
                .iter()
                .map(type_name)
                .filter(|name| name != "null")
                .collect();
            names.dedup();
            return names.join("|");
        }
    }
    let kind = match &schema["type"] {
        Value::String(kind) => kind.as_str(),
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null")
            .unwrap_or("any"),
        _ => "any",
    };
    match kind {
        "integer" => "number".to_owned(),
        "array" => format!("{}[]", type_name(&schema["items"])),
        other => other.to_owned(),
    }
}

pub struct ToolHints {
    config: ToolHintsConfig,
    failed: Mutex<BTreeMap<String, Instant>>,
}

impl ToolHints {
    #[must_use]
    pub const fn new(config: ToolHintsConfig) -> Self {
        Self {
            config,
            failed: Mutex::new(BTreeMap::new()),
        }
    }

    pub async fn text(
        &self,
        catalog: &ToolCatalog,
        servers: impl Iterator<Item = (&str, &McpServer)>,
        policy: &ChannelPolicy,
        secrets: &SecretEnv,
    ) -> String {
        let fetches = servers
            .filter(|(server, _)| !self.failed_recently(server))
            .map(|(server, definition)| async move {
                let listed =
                    tokio::time::timeout(FETCH_LIMIT, catalog.describe(server, definition, secrets))
                        .await
                        .unwrap_or_else(|_| Err("timed out".to_owned()));
                match listed {
                    Ok(tools) => Some((server.to_owned(), tools)),
                    Err(error) => {
                        self.remember_failure(server);
                        eprintln!(
                            "{}",
                            json!({ "event": "tool_hints_unavailable", "server": server, "error": error })
                        );
                        None
                    }
                }
            });
        let listed = join_all(fetches).await.into_iter().flatten().collect();
        self.config.render(policy, &listed)
    }

    fn failed_recently(&self, server: &str) -> bool {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(server)
            .is_some_and(|at| at.elapsed() < RETRY_AFTER)
    }

    fn remember_failure(&self, server: &str) {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(server.to_owned(), Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(server_chars: usize) -> ToolHintsConfig {
        ToolHintsConfig {
            intro: "Call directly:".to_owned(),
            call: "tools.mcp__{server}__{tool}({args})".to_owned(),
            server_chars,
            servers: BTreeMap::from([("home".to_owned(), vec!["light".to_owned()])]),
        }
    }

    fn tool(name: &str, input_schema: Value) -> ToolInfo {
        ToolInfo {
            name: name.to_owned(),
            input_schema,
        }
    }

    fn policy() -> ChannelPolicy {
        ChannelPolicy {
            allow: vec!["mcp__home__*".into(), "mcp__infra__*".into()],
            deny: vec!["mcp__infra__restart".into()],
            mcp_servers: vec![],
        }
    }

    fn listed() -> BTreeMap<String, Vec<ToolInfo>> {
        BTreeMap::from([
            (
                "infra".to_owned(),
                vec![
                    tool("time_now", json!({ "type": "object" })),
                    tool("restart", json!({})),
                    tool(
                        "alarm_set",
                        json!({
                            "properties": {
                                "label": { "type": ["string", "null"] },
                                "at": { "type": "string" },
                                "repeat": { "enum": ["daily", "weekdays"] },
                                "days": { "type": "array", "items": { "type": "integer" } },
                                "volume": { "anyOf": [{ "type": "number" }, { "type": "null" }] },
                            },
                            "required": ["at"],
                        }),
                    ),
                ],
            ),
            (
                "home".to_owned(),
                vec![tool("light", json!({})), tool("fan", json!({}))],
            ),
        ])
    }

    #[test]
    fn allowed_tools_are_listed_with_their_arguments_in_a_stable_order() {
        assert_eq!(
            config(1000).render(&policy(), &listed()),
            "Call directly:\n\
             tools.mcp__home__light()\n\
             tools.mcp__infra__alarm_set({at: string, days?: number[], label?: string, repeat?: \"daily\"|\"weekdays\", volume?: number})\n\
             tools.mcp__infra__time_now()\n"
        );
    }

    #[test]
    fn a_large_server_is_capped_and_an_empty_list_adds_nothing() {
        let text = config(40).render(&policy(), &listed());
        assert_eq!(text, "Call directly:\ntools.mcp__home__light()\n");
        assert_eq!(config(1000).render(&policy(), &BTreeMap::new()), "");
    }

    #[test]
    fn a_call_template_without_placeholders_is_rejected() {
        let mut broken = config(1000);
        broken.call = "tools.{tool}({args})".to_owned();
        assert!(broken.check().is_err());
        assert!(config(1000).check().is_ok());
    }
}
