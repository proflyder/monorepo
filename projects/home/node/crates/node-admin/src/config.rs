use std::net::Ipv4Addr;
use std::path::Path;

use anyhow::{Context, ensure};
use node_egress::hosts::{HostName, HostPattern};
use node_gitcred::repository::Repository;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::instance::Instance;

const MAX_NAME: usize = 40;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeConfig {
    pub node: String,
    pub relay: Relay,
    pub resolvers: Vec<Ipv4Addr>,
    pub guard: Map<String, Value>,
    pub github_app: Option<GitHubApp>,
    pub private_probe_host: Option<String>,
    pub owner: InstanceConfig,
    pub assistant: InstanceConfig,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relay {
    pub address: Ipv4Addr,
    pub port: u16,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubApp {
    pub app_id: u64,
    pub installation_id: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceConfig {
    pub hosts: Vec<String>,
    pub repositories: Vec<String>,
    pub adapter: Map<String, Value>,
}

impl NodeConfig {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn parse(text: &[u8]) -> anyhow::Result<Self> {
        let config: Self = serde_json::from_slice(text)?;
        config.check()?;
        Ok(config)
    }

    #[must_use]
    pub const fn instance(&self, instance: Instance) -> &InstanceConfig {
        match instance {
            Instance::Owner => &self.owner,
            Instance::Assistant => &self.assistant,
        }
    }

    fn check(&self) -> anyhow::Result<()> {
        ensure!(
            (1..=MAX_NAME).contains(&self.node.len())
                && self
                    .node
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "node must be a short lower-case name"
        );
        ensure!(self.relay.port > 0, "relay.port is missing");
        ensure!(
            !self.relay.address.is_unspecified() && !self.relay.address.is_broadcast(),
            "relay.address is not a host"
        );
        ensure!(!self.resolvers.is_empty(), "resolvers is empty");
        ensure!(!self.guard.is_empty(), "guard is empty");
        if let Some(app) = &self.github_app {
            ensure!(
                app.app_id > 0 && app.installation_id > 0,
                "github_app is incomplete"
            );
        }
        if let Some(host) = &self.private_probe_host {
            ensure!(
                HostName::parse(host).is_ok(),
                "private_probe_host is not a name"
            );
        }
        for instance in Instance::ALL {
            let config = self.instance(instance);
            for host in &config.hosts {
                ensure!(
                    host.parse::<HostPattern>().is_ok(),
                    "{instance}.hosts: {host:?} is not a host pattern"
                );
            }
            for repository in &config.repositories {
                ensure!(
                    Repository::parse(repository).is_ok(),
                    "{instance}.repositories: {repository:?} is not a repository"
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const EXAMPLE: &[u8] = include_bytes!("../../../node.example.json");

    pub fn example() -> NodeConfig {
        NodeConfig::parse(EXAMPLE).expect("example")
    }

    fn edited(edit: impl FnOnce(&mut Value)) -> anyhow::Result<NodeConfig> {
        let mut value: Value = serde_json::from_slice(EXAMPLE)?;
        edit(&mut value);
        NodeConfig::parse(value.to_string().as_bytes())
    }

    #[test]
    fn the_example_is_valid() {
        assert!(edited(|_| ()).is_ok());
    }

    #[test]
    fn values_that_could_widen_access_are_refused() {
        let edits: [fn(&mut Value); 12] = [
            |value| value["extra"] = 1.into(),
            |value| value["node"] = "Node A".into(),
            |value| value["relay"]["port"] = 0.into(),
            |value| value["relay"]["address"] = "0.0.0.0".into(),
            |value| value["relay"]["address"] = "relay.example.com".into(),
            |value| value["resolvers"] = serde_json::json!([]),
            |value| value["guard"] = serde_json::json!({}),
            |value| value["github_app"]["app_id"] = 0.into(),
            |value| value["owner"]["hosts"] = serde_json::json!(["*"]),
            |value| value["owner"]["hosts"] = serde_json::json!(["10.0.0.1"]),
            |value| value["assistant"]["repositories"] = serde_json::json!(["owner/*"]),
            |value| value["private_probe_host"] = "localhost".into(),
        ];
        for (index, edit) in edits.into_iter().enumerate() {
            assert!(edited(edit).is_err(), "edit {index}");
        }
    }
}
