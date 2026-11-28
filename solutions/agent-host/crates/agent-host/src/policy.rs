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
    let mut deny = default_deny.to_vec();
    deny.extend(channel.deny_tools.iter().cloned());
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
