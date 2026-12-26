use anyhow::{Context, ensure};
use node_release::agent::Agent;
use serde_json::{Map, Value, json};

use crate::config::NodeConfig;

const INSTANCES: &str = "providerInstances";

pub fn merged(existing: Option<&[u8]>, config: &NodeConfig) -> anyhow::Result<String> {
    let mut settings: Map<String, Value> = match existing {
        Some(text) => serde_json::from_slice(text).context("the T3 settings are damaged")?,
        None => Map::new(),
    };
    settings.insert("enablePreviewTunnel".to_owned(), false.into());
    settings.insert("enableProviderUpdateChecks".to_owned(), false.into());
    settings
        .entry("defaultRuntimeMode")
        .or_insert_with(|| "approval-required".into());
    let instances = object(&mut settings, INSTANCES)?;
    for agent in Agent::ALL {
        let instance = object(instances, agent.driver())?;
        instance.insert("driver".to_owned(), agent.driver().into());
        if let Some(program) = config.agents.get(&agent) {
            object(instance, "config")?.insert("binaryPath".to_owned(), json!(program));
        }
    }
    for (name, instance) in instances.iter_mut() {
        let offered = config
            .agents
            .keys()
            .any(|agent| instance["driver"] == agent.driver());
        instance
            .as_object_mut()
            .with_context(|| format!("{INSTANCES}.{name} is not an object"))?
            .insert("enabled".to_owned(), offered.into());
    }
    ensure!(!instances.is_empty(), "no agent is configured");
    Ok(serde_json::to_string_pretty(&settings)? + "\n")
}

fn object<'a>(
    parent: &'a mut Map<String, Value>,
    key: &str,
) -> anyhow::Result<&'a mut Map<String, Value>> {
    parent
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .with_context(|| format!("{key} in the T3 settings is not an object"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;

    fn read(existing: Option<&Value>, config: &NodeConfig) -> Value {
        let existing = existing.map(ToString::to_string);
        let text = merged(existing.as_deref().map(str::as_bytes), config).expect("settings");
        serde_json::from_str(&text).expect("json")
    }

    #[test]
    fn an_agent_that_is_not_listed_is_switched_off_at_every_start() {
        let mut config = example();
        config.agents.remove(&Agent::Codex);
        let before = json!({INSTANCES: {
            "codex": {"driver": "codex", "enabled": true},
            "second": {"driver": "codex", "enabled": true},
            "cursor": {"driver": "cursor", "enabled": true},
        }});
        let settings = read(Some(&before), &config);
        for name in ["codex", "second", "cursor"] {
            assert_eq!(settings[INSTANCES][name]["enabled"], false, "{name}");
        }
        let claude = &settings[INSTANCES]["claudeAgent"];
        assert_eq!(claude["enabled"], true);
        assert_eq!(
            claude["config"]["binaryPath"],
            json!(config.agents[&Agent::Claude])
        );
    }

    #[test]
    fn a_new_t3_asks_before_it_acts_and_a_later_choice_stays() {
        let settings = read(None, &example());
        assert_eq!(settings["defaultRuntimeMode"], "approval-required");
        assert_eq!(settings["enablePreviewTunnel"], false);
        let chosen = json!({
            "defaultRuntimeMode": "full-access",
            "enablePreviewTunnel": true,
            "theme": "dark",
        });
        let settings = read(Some(&chosen), &example());
        assert_eq!(settings["defaultRuntimeMode"], "full-access");
        assert_eq!(settings["enablePreviewTunnel"], false);
        assert_eq!(settings["theme"], "dark");
        assert!(merged(Some(b"{"), &example()).is_err());
    }
}
