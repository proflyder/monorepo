use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::instance::Instance;
use crate::layout::STATE;
use node_release::root::Root;
use node_release::system::replace_file;
use node_release::version::Version;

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
