use std::path::Path;

use anyhow::ensure;
use node_release::agent::{Agent, names};
use node_release::bundle::contents::lacking;

pub fn require_installed(tree: &Path, agents: &[Agent]) -> anyhow::Result<()> {
    let missing = lacking(tree, agents)?;
    ensure!(
        missing.is_empty(),
        "node.json chooses {}, but the installed version has no {}: run `node-admin update` with the bundle of the installed version and the files that `node-admin downloads` lists, or take the agent out of `agents` in node.json",
        names(agents),
        missing.join(", ")
    );
    Ok(())
}
