use std::collections::BTreeMap;

use crate::config::{Channel, InstanceConfig};
use crate::runner::RunnerError;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelPolicy {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub mcp_servers: Vec<String>,
}

impl ChannelPolicy {
    #[must_use]
    pub fn allows(&self, tool: &str) -> bool {
        !self.deny.iter().any(|pattern| matches(pattern, tool))
            && self.allow.iter().any(|pattern| matches(pattern, tool))
    }
}

#[must_use]
pub fn matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let (first, rest) = (parts[0], &parts[1..]);
    let Some(mut remaining) = name.strip_prefix(first) else {
        return false;
    };
    let last = rest.len() - 1;
    for (index, part) in rest.iter().enumerate() {
        if index == last {
            return remaining.ends_with(part);
        }
        match remaining.find(part) {
            Some(position) => remaining = &remaining[position + part.len()..],
            None => return false,
        }
    }
    true
}

pub fn resolve(
    config: &InstanceConfig,
    default_deny: &[String],
) -> Result<BTreeMap<String, ChannelPolicy>, RunnerError> {
    config
        .channels
        .iter()
        .map(|(name, channel)| {
            Ok((
                name.clone(),
                resolve_channel(config, channel, default_deny)?,
            ))
        })
        .collect()
}

fn resolve_channel(
    config: &InstanceConfig,
    channel: &Channel,
    default_deny: &[String],
) -> Result<ChannelPolicy, RunnerError> {
    let mut allow = Vec::new();
    for toolset in &channel.toolsets {
        let patterns = config
            .toolsets
            .get(toolset)
            .ok_or_else(|| RunnerError::Config(format!("unknown toolset {toolset}")))?;
        allow.extend(patterns.iter().cloned());
    }
    allow.extend(channel.allow_tools.iter().cloned());
    if config.tracks.is_some() {
        allow.push(crate::tracks::TOOL_PATTERN.to_owned());
    }
    if crate::watch::mcp::enabled(config) {
        allow.push(crate::watch::mcp::TOOL_PATTERN.to_owned());
    }
    allow.extend(config.write_tools.grants(&channel.write_scopes));
    let mut deny = default_deny.to_vec();
    deny.extend(channel.deny_tools.iter().cloned());
    deny.extend(config.write_tools.denied_in(&channel.write_scopes));
    let mcp_servers = channel
        .mcp_servers
        .clone()
        .unwrap_or_else(|| config.mcp_servers.keys().cloned().collect());
    dedup(&mut allow);
    dedup(&mut deny);
    Ok(ChannelPolicy {
        allow,
        deny,
        mcp_servers,
    })
}

pub const SERVER_TOOLS_PLACEHOLDER: &str = "{server_tools}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerTools {
    All,
    Exact(Vec<String>),
    Discover,
}

#[must_use]
pub fn server_tools(policy: &ChannelPolicy, server: &str) -> ServerTools {
    let prefix = format!("mcp__{server}__");
    let whole = format!("{prefix}*");
    let targets_server = |pattern: &&String| pattern.starts_with(&prefix);
    let denies_server = policy.deny.iter().any(|pattern| targets_server(&pattern));
    if policy.allow.contains(&whole) && !denies_server {
        return ServerTools::All;
    }
    let patterns: Vec<&String> = policy.allow.iter().filter(targets_server).collect();
    if patterns.iter().any(|pattern| pattern.contains('*')) {
        return ServerTools::Discover;
    }
    ServerTools::Exact(
        patterns
            .into_iter()
            .filter(|pattern| policy.allows(pattern))
            .map(|pattern| pattern[prefix.len()..].to_owned())
            .collect(),
    )
}

#[must_use]
pub fn allowed_discovered(policy: &ChannelPolicy, server: &str, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| policy.allows(&format!("mcp__{server}__{name}")))
        .cloned()
        .collect()
}

#[must_use]
pub fn server_tools_value(tools: Option<&[String]>) -> String {
    tools.map_or_else(String::new, |tools| {
        serde_json::to_string(tools).unwrap_or_else(|_| "[]".to_owned())
    })
}

fn dedup(values: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    values.retain(|value| seen.insert(value.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_patterns() {
        assert!(matches("mcp__home__*", "mcp__home__light_on"));
        assert!(matches("*__read_*", "mcp__github__read_file"));
        assert!(matches("shell", "shell"));
        assert!(!matches("shell", "shell_exec"));
        assert!(!matches("mcp__home__*", "mcp__infra__restart"));
        assert!(matches("*", "anything"));
    }

    #[test]
    fn server_tools_are_exact_unrestricted_or_discovered() {
        let policy = ChannelPolicy {
            allow: vec![
                "mcp__home__*".into(),
                "mcp__infra__status".into(),
                "mcp__infra__logs".into(),
            ],
            deny: vec!["mcp__infra__logs".into()],
            mcp_servers: vec![],
        };
        assert_eq!(server_tools(&policy, "home"), ServerTools::All);
        assert_eq!(
            server_tools(&policy, "infra"),
            ServerTools::Exact(vec!["status".into()])
        );
        assert_eq!(server_tools(&policy, "music"), ServerTools::Exact(vec![]));
        assert_eq!(
            server_tools_value(Some(&["status".to_owned()])),
            "[\"status\"]"
        );
        assert_eq!(server_tools_value(Some(&[])), "[]");
        assert_eq!(server_tools_value(None), "");
        let partial = ChannelPolicy {
            allow: vec!["mcp__infra__get_*".into()],
            ..ChannelPolicy::default()
        };
        assert_eq!(server_tools(&partial, "infra"), ServerTools::Discover);
        let denied = ChannelPolicy {
            allow: vec!["mcp__home__*".into()],
            deny: vec!["mcp__home__StationAlarm*".into()],
            mcp_servers: vec![],
        };
        assert_eq!(server_tools(&denied, "home"), ServerTools::Discover);
        let listed = [
            "HassTurnOn".to_owned(),
            "StationAlarmSet".to_owned(),
            "GetLiveContext".to_owned(),
        ];
        assert_eq!(
            allowed_discovered(&denied, "home", &listed),
            vec!["HassTurnOn".to_owned(), "GetLiveContext".to_owned()]
        );
        assert_eq!(
            allowed_discovered(&partial, "infra", &["get_a".to_owned(), "set_a".to_owned()]),
            vec!["get_a".to_owned()]
        );
    }

    #[test]
    fn deny_wins_over_allow() {
        let policy = ChannelPolicy {
            allow: vec!["mcp__infra__*".into()],
            deny: vec!["mcp__infra__restart*".into()],
            mcp_servers: vec![],
        };
        assert!(policy.allows("mcp__infra__status"));
        assert!(!policy.allows("mcp__infra__restart_pod"));
        assert!(!policy.allows("shell"));
    }
}
