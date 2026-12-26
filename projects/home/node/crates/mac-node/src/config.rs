use std::collections::BTreeMap;
use std::net::SocketAddrV4;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, ensure};
use node_release::agent::Agent;
use node_release::connection::{AndroidApp, Connection};
use serde::{Deserialize, Serialize};

const FIRST_PERSON: u32 = 501;
const FIRST_OPEN_PORT: u16 = 1024;
const DESKTOP_T3_PORT: u16 = 3773;
pub const T3_PORT: u16 = 3783;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MacConfig {
    pub node: String,
    pub owner: Owner,
    pub agents: BTreeMap<Agent, PathBuf>,
    pub path: Vec<PathBuf>,
    pub t3_port: u16,
    pub relay_address: SocketAddrV4,
    pub relay_key: String,
    pub client_relay_address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub android_app: Option<AndroidApp>,
}

impl MacConfig {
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

    pub fn text(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string_pretty(self)? + "\n")
    }

    #[must_use]
    pub fn origin(&self) -> String {
        format!("127.0.0.1:{}", self.t3_port)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        Connection {
            node: &self.node,
            relay_address: self.relay_address,
            relay_key: &self.relay_key,
            client_relay_address: &self.client_relay_address,
            android_app: self.android_app.as_ref(),
        }
        .check()?;
        ensure!(
            is_account(&self.owner.name) && self.owner.uid >= FIRST_PERSON && self.owner.gid > 0,
            "owner is not the account of a person"
        );
        ensure!(is_plain(&self.owner.home), "owner.home is not a folder");
        ensure!(
            !self.agents.is_empty(),
            "agents is empty: install Claude Code or Codex first, then name its program"
        );
        ensure!(
            self.agents
                .values()
                .chain(&self.path)
                .all(|path| is_plain(path)),
            "agents and path need absolute paths without `..` and `:`"
        );
        ensure!(
            self.t3_port >= FIRST_OPEN_PORT && self.t3_port != DESKTOP_T3_PORT,
            "t3_port must be above 1023 and not {DESKTOP_T3_PORT}, the port of a desktop T3"
        );
        Ok(())
    }
}

fn is_account(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '_', '.'])
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn is_plain(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        && path
            .to_str()
            .is_some_and(|text| !text.contains(':') && !text.contains(char::is_control))
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub const EXAMPLE: &[u8] = include_bytes!("../../../mac-node.example.json");

    pub fn example() -> MacConfig {
        MacConfig::parse(EXAMPLE).expect("example")
    }

    fn edited(edit: impl FnOnce(&mut Value)) -> anyhow::Result<MacConfig> {
        let mut value: Value = serde_json::from_slice(EXAMPLE)?;
        edit(&mut value);
        MacConfig::parse(value.to_string().as_bytes())
    }

    #[test]
    fn the_example_is_valid_and_survives_writing() {
        let text = example().text().expect("text");
        assert_eq!(
            MacConfig::parse(text.as_bytes()).expect("again").owner,
            example().owner
        );
    }

    #[test]
    fn values_that_could_widen_access_are_refused() {
        let edits: [fn(&mut Value); 14] = [
            |value| value["extra"] = 1.into(),
            |value| value["owner"]["uid"] = 0.into(),
            |value| value["owner"]["uid"] = 70.into(),
            |value| value["owner"]["name"] = "_agentnode".into(),
            |value| value["owner"]["name"] = "a b".into(),
            |value| value["owner"]["home"] = "Users/owner".into(),
            |value| value["agents"] = json!({}),
            |value| value["agents"] = json!({"cursor": "/opt/cursor"}),
            |value| value["agents"]["codex"] = "codex".into(),
            |value| value["path"] = json!(["/opt/a:/tmp"]),
            |value| value["path"] = json!(["/opt/../tmp"]),
            |value| value["t3_port"] = 3773.into(),
            |value| value["t3_port"] = 80.into(),
            |value| value["relay_key"] = "ab".into(),
        ];
        for (index, edit) in edits.into_iter().enumerate() {
            assert!(edited(edit).is_err(), "edit {index}");
        }
    }
}
