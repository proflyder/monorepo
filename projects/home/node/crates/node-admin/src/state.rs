use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::instance::Instance;
use crate::layout::{CURRENT, Root, STATE};
use crate::system::replace_file;
use crate::version::Version;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub assistant_enabled: bool,
    pub previous: Option<Version>,
}

impl State {
    pub fn load(root: &Root) -> anyhow::Result<Self> {
        let text = std::fs::read(root.path(STATE)).context("cannot read the node state")?;
        serde_json::from_slice(&text).context("the node state is damaged")
    }

    pub fn save(&self, root: &Root) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        replace_file(&root.path(STATE), &text, 0o600, |_| Ok(()))
            .context("cannot write the node state")
    }

    #[must_use]
    pub fn enabled(&self) -> Vec<Instance> {
        Instance::ALL
            .into_iter()
            .filter(|&instance| instance == Instance::Owner || self.assistant_enabled)
            .collect()
    }
}

pub fn installed_version(root: &Root) -> anyhow::Result<Option<Version>> {
    match std::fs::read_link(root.path(CURRENT)) {
        Ok(target) => target
            .file_name()
            .and_then(|name| Path::new(name).to_str())
            .and_then(|name| name.parse().ok())
            .map(Some)
            .context("the current version link is damaged"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("cannot read the current version link"),
    }
}
