use anyhow::Context;
use node_release::root::Root;
use node_release::system::replace_file;
use node_release::version::Version;
use serde::{Deserialize, Serialize};

use crate::layout::STATE;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub previous: Option<Version>,
    pub joined: bool,
}

impl State {
    pub fn load(root: &Root) -> anyhow::Result<Self> {
        match std::fs::read(root.path(STATE)) {
            Ok(text) => serde_json::from_slice(&text).context("the node state is damaged"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).context("cannot read the node state"),
        }
    }

    pub fn save(&self, root: &Root) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        replace_file(&root.path(STATE), &text, 0o600, |_| Ok(()))
            .context("cannot write the node state")
    }
}
