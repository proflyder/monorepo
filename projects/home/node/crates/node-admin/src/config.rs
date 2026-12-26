use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

use anyhow::{Context, ensure};
use node_egress::hosts::{HostName, HostPattern};
use node_gitcred::repository::Repository;
use node_release::connection::{AndroidApp, Connection};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::instance::Instance;
use node_release::agent::{Agent, names};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeConfig {
    pub node: String,
    #[serde(default = "Agent::every")]
    pub agents: Vec<Agent>,
    pub relay_address: SocketAddrV4,
    pub relay_key: String,
    pub client_relay_address: String,
    pub resolvers: Vec<Ipv4Addr>,
    pub android_app: Option<AndroidApp>,
    pub github_app: Option<GitHubApp>,
    pub private_probe_host: Option<String>,
    pub owner: OwnerConfig,
    pub assistant: AssistantConfig,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubApp {
    pub app_id: u64,
    pub installation_id: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerConfig {
    pub hosts: Vec<String>,
    pub repositories: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantConfig {
    pub hosts: Vec<String>,
    pub repositories: Vec<String>,
    pub targets: Map<String, Value>,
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
    pub fn hosts(&self, instance: Instance) -> &[String] {
        match instance {
            Instance::Owner => &self.owner.hosts,
            Instance::Assistant => &self.assistant.hosts,
        }
    }

    #[must_use]
    pub fn repositories(&self, instance: Instance) -> &[String] {
        match instance {
            Instance::Owner => &self.owner.repositories,
            Instance::Assistant => &self.assistant.repositories,
        }
    }

    #[must_use]
    pub fn agents_of(&self, instance: Instance) -> Vec<Agent> {
        instance
            .agents()
            .iter()
            .copied()
            .filter(|agent| self.agents.contains(agent))
            .collect()
    }

    pub fn allow_assistant(&self) -> anyhow::Result<()> {
        ensure!(
            !self.agents_of(Instance::Assistant).is_empty(),
            "the assistant may run only {}, and `agents` in node.json does not list it: add it, or keep the assistant off with `node-admin assistant disable`",
            names(Instance::Assistant.agents())
        );
        ensure!(
            self.assistant.targets.values().any(has_targets),
            "no client of the assistant has a target: add at least one to assistant.targets in node.json"
        );
        Ok(())
    }

    fn check(&self) -> anyhow::Result<()> {
        Connection {
            node: &self.node,
            relay_address: self.relay_address,
            relay_key: &self.relay_key,
            client_relay_address: &self.client_relay_address,
            android_app: self.android_app.as_ref(),
        }
        .check()?;
        ensure!(
            !self.agents.is_empty(),
            "agents is empty: list at least one of {}",
            names(&Agent::ALL)
        );
        ensure!(
            Agent::ALL.iter().all(|agent| self
                .agents
                .iter()
                .filter(|&other| other == agent)
                .count()
                <= 1),
            "agents names one agent twice"
        );
        ensure!(!self.resolvers.is_empty(), "resolvers is empty");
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
            for host in self.hosts(instance) {
                ensure!(
                    host.parse::<HostPattern>().is_ok(),
                    "{instance}.hosts: {host:?} is not a host pattern"
                );
            }
            for repository in self.repositories(instance) {
                ensure!(
                    Repository::parse(repository).is_ok(),
                    "{instance}.repositories: {repository:?} is not a repository"
                );
            }
        }
        Ok(())
    }
}

fn has_targets(client: &Value) -> bool {
    client["targets"]
        .as_object()
        .is_some_and(|targets| !targets.is_empty())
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
    fn without_a_choice_a_node_has_every_agent() {
        let config = edited(|value| {
            value.as_object_mut().expect("object").remove("agents");
        });
        assert_eq!(config.expect("config").agents, Agent::ALL);
    }

    #[test]
    fn the_assistant_needs_an_agent_it_may_run() {
        let config = |agents: &[&str]| {
            edited(|value| {
                value["agents"] = agents.into();
                value["assistant"]["targets"] =
                    serde_json::json!({"client": {"targets": {"home": {}}}});
            })
            .expect("config")
        };
        assert!(config(&["claude"]).allow_assistant().is_ok());
        let error = config(&["codex"])
            .allow_assistant()
            .expect_err("codex only");
        assert!(error.to_string().contains("only claude"), "{error}");
    }

    #[test]
    fn values_that_could_widen_access_are_refused() {
        let edits: [fn(&mut Value); 28] = [
            |value| value["extra"] = 1.into(),
            |value| value["agents"] = serde_json::json!([]),
            |value| value["agents"] = serde_json::json!(["codex", "codex"]),
            |value| value["agents"] = serde_json::json!(["cursor"]),
            |value| value["agents"] = "codex".into(),
            |value| value["agents"] = Value::Null,
            |value| value["node"] = "Node A".into(),
            |value| value["relay_address"] = "192.0.2.10:0".into(),
            |value| value["relay_address"] = "192.0.2.10".into(),
            |value| value["relay_address"] = "0.0.0.0:7443".into(),
            |value| value["relay_address"] = "relay.example.com:7443".into(),
            |value| value["relay_key"] = "ab".into(),
            |value| value["relay_key"] = "AB".repeat(32).into(),
            |value| value["client_relay_address"] = "relay.example.com".into(),
            |value| value["client_relay_address"] = "relay.example.com:0".into(),
            |value| value["resolvers"] = serde_json::json!([]),
            |value| value["guard"] = serde_json::json!({"node_name": "other"}),
            |value| value["android_app"]["package"] = "app".into(),
            |value| value["android_app"]["package"] = "com.example.*".into(),
            |value| value["android_app"]["signing_certificate_sha256"] = "CD".repeat(32).into(),
            |value| value["android_app"] = serde_json::json!({"package": "com.example.app"}),
            |value| value["github_app"]["app_id"] = 0.into(),
            |value| value["owner"]["hosts"] = serde_json::json!(["*"]),
            |value| value["owner"]["hosts"] = serde_json::json!(["10.0.0.1"]),
            |value| value["assistant"]["repositories"] = serde_json::json!(["owner/*"]),
            |value| value["owner"]["targets"] = serde_json::json!({}),
            |value| value["assistant"]["targets"] = serde_json::json!([]),
            |value| value["private_probe_host"] = "localhost".into(),
        ];
        for (index, edit) in edits.into_iter().enumerate() {
            assert!(edited(edit).is_err(), "edit {index}");
        }
    }
}
