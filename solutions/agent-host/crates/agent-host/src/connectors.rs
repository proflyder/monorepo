use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::InstanceConfig;

pub const HEAL_BACKOFF: Duration = Duration::from_secs(600);
pub const MISSING_TOOL_MARKERS: [&str; 3] = ["нет инструмента", "tool_missing", "missing tool"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: String,
    pub patterns: Vec<String>,
}

impl Group {
    fn present(&self, tools: &[String]) -> bool {
        tools
            .iter()
            .any(|tool| self.patterns.iter().any(|pattern| matches(pattern, tool)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Unchecked,
    Present,
    Missing,
}

#[derive(Default)]
struct GroupState {
    ok: Option<bool>,
    seen_at: Option<f64>,
}

#[derive(Default)]
struct State {
    groups: BTreeMap<String, GroupState>,
    healed_at: Option<f64>,
    last_heal: Option<Instant>,
}

pub struct ConnectorHealth {
    required: BTreeMap<String, Vec<Group>>,
    backoff: Duration,
    state: Mutex<State>,
}

#[must_use]
pub fn matches(pattern: &str, tool: &str) -> bool {
    pattern
        .strip_suffix('*')
        .map_or(pattern == tool, |prefix| tool.starts_with(prefix))
}

#[must_use]
pub fn group_label(pattern: &str) -> String {
    let name = pattern.strip_prefix("mcp__").unwrap_or(pattern);
    let name = name.strip_prefix("claude_ai_").unwrap_or(name);
    let server = name
        .split("__")
        .next()
        .unwrap_or(name)
        .trim_end_matches('*');
    server.replace('_', " ")
}

#[must_use]
pub fn groups(patterns: &[String]) -> Vec<Group> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for pattern in patterns {
        grouped
            .entry(group_label(pattern))
            .or_default()
            .push(pattern.clone());
    }
    grouped
        .into_iter()
        .map(|(label, patterns)| Group { label, patterns })
        .collect()
}

#[must_use]
pub fn notice(labels: &[String]) -> String {
    format!("коннекторы claude.ai недоступны: {}", labels.join(", "))
}

#[must_use]
pub fn reports_missing_tool(text: &str) -> bool {
    let lower = text.to_lowercase();
    MISSING_TOOL_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

impl ConnectorHealth {
    #[must_use]
    pub fn new(required: BTreeMap<String, Vec<String>>, backoff: Duration) -> Self {
        let required = required
            .into_iter()
            .filter(|(_, patterns)| !patterns.is_empty())
            .map(|(channel, patterns)| (channel, groups(&patterns)))
            .collect();
        Self {
            required,
            backoff,
            state: Mutex::default(),
        }
    }

    #[must_use]
    pub fn from_config(config: &InstanceConfig) -> Self {
        let required = config
            .channels
            .iter()
            .map(|(name, channel)| (name.clone(), channel.required_connectors.clone()))
            .collect();
        Self::new(required, HEAL_BACKOFF)
    }

    #[must_use]
    pub fn requires(&self, channel: &str) -> bool {
        self.required.contains_key(channel)
    }

    pub fn missing(&self, channel: &str, tools: &[String]) -> Vec<String> {
        let Some(groups) = self.required.get(channel) else {
            return Vec::new();
        };
        let verdicts: Vec<(String, bool)> = groups
            .iter()
            .map(|group| (group.label.clone(), group.present(tools)))
            .collect();
        self.record(&verdicts);
        verdicts
            .into_iter()
            .filter(|(_, ok)| !ok)
            .map(|(label, _)| label)
            .collect()
    }

    fn record(&self, verdicts: &[(String, bool)]) {
        let now = crate::store::now();
        let mut state = self.lock();
        for (label, ok) in verdicts {
            let entry = state.groups.entry(label.clone()).or_default();
            entry.ok = Some(*ok);
            entry.seen_at = Some(now);
        }
        drop(state);
    }

    pub fn mark_missing(&self, channel: &str, text: &str) -> Vec<String> {
        let Some(groups) = self.required.get(channel) else {
            return Vec::new();
        };
        let lower = text.to_lowercase();
        let named: Vec<&Group> = groups
            .iter()
            .filter(|group| lower.contains(&group.label.to_lowercase()))
            .collect();
        let hit = if named.is_empty() {
            groups.iter().collect()
        } else {
            named
        };
        let verdicts: Vec<(String, bool)> = hit
            .iter()
            .map(|group| (group.label.clone(), false))
            .collect();
        self.record(&verdicts);
        verdicts.into_iter().map(|(label, _)| label).collect()
    }

    pub fn try_heal(&self) -> bool {
        let mut state = self.lock();
        if state
            .last_heal
            .is_some_and(|last| last.elapsed() < self.backoff)
        {
            return false;
        }
        state.last_heal = Some(Instant::now());
        state.healed_at = Some(crate::store::now());
        true
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let state = self.lock();
        let groups: serde_json::Map<String, Value> = self
            .required
            .values()
            .flatten()
            .map(|group| {
                let entry = state.groups.get(&group.label);
                let status = match entry.and_then(|entry| entry.ok) {
                    Some(true) => "ok",
                    Some(false) => "missing",
                    None => "unchecked",
                };
                (
                    group.label.clone(),
                    json!({
                        "status": status,
                        "seen_at": entry.and_then(|entry| entry.seen_at),
                    }),
                )
            })
            .collect();
        json!({ "groups": groups, "healed_at": state.healed_at })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(patterns: &[&str]) -> ConnectorHealth {
        let mut required = BTreeMap::new();
        required.insert(
            "watch".to_owned(),
            patterns
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
        );
        ConnectorHealth::new(required, Duration::from_secs(600))
    }

    #[test]
    fn groups_are_labelled_by_server() {
        assert_eq!(group_label("mcp__claude_ai_Slack__*"), "Slack");
        assert_eq!(
            group_label("mcp__claude_ai_Atlassian_MCP__getJiraIssue"),
            "Atlassian MCP"
        );
        assert_eq!(group_label("mcp__account_mail__*"), "account mail");
    }

    #[test]
    fn missing_groups_are_reported_by_label() {
        let health = health(&["mcp__claude_ai_Slack__*", "mcp__claude_ai_Notes__read"]);
        let tools = vec!["mcp__claude_ai_Slack__send".to_owned(), "Read".to_owned()];
        assert_eq!(health.missing("watch", &tools), ["Notes"]);
        assert!(health.missing("other", &[]).is_empty());
        assert_eq!(health.status()["groups"]["Slack"]["status"], "ok");
        assert_eq!(health.status()["groups"]["Notes"]["status"], "missing");
    }

    #[test]
    fn heal_backs_off() {
        let health = health(&["mcp__claude_ai_Slack__*"]);
        assert!(health.try_heal());
        assert!(!health.try_heal());
        assert!(health.status()["healed_at"].is_number());
    }

    #[test]
    fn missing_tool_text_names_the_group() {
        let health = health(&["mcp__claude_ai_Slack__*", "mcp__claude_ai_Notes__*"]);
        assert!(reports_missing_tool("Нет инструмента Slack"));
        assert_eq!(
            health.mark_missing("watch", "нет инструмента slack"),
            ["Slack"]
        );
        assert_eq!(
            health.mark_missing("watch", "нет инструмента"),
            ["Notes", "Slack"]
        );
    }
}
