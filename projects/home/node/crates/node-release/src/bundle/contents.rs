use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, ensure};

use super::archive::relative;
use super::components::{self, ContentKind, belongs_to, chosen};
use super::{Manifest, Product};
use crate::agent::Agent;
use crate::system::remove_if_present;

pub fn manifest(tree: &Path) -> anyhow::Result<Manifest> {
    let text = std::fs::read(tree.join("manifest.json")).context("the bundle has no manifest")?;
    let manifest: Manifest =
        serde_json::from_slice(&text).context("the manifest does not parse")?;
    components::check(&manifest.components)?;
    Ok(manifest)
}

pub fn check(tree: &Path, product: &Product, agents: &[Agent]) -> anyhow::Result<()> {
    let own = product
        .programs
        .iter()
        .map(|program| format!("bin/{program}"));
    for path in own.chain([product.server.to_owned()]) {
        ensure!(tree.join(&path).is_file(), "the bundle has no {path}");
    }
    let missing = lacking(tree, agents)?;
    ensure!(
        missing.is_empty(),
        "the bundle has no {}",
        missing.join(", ")
    );
    Ok(())
}

pub fn lacking(tree: &Path, agents: &[Agent]) -> anyhow::Result<Vec<String>> {
    let manifest = manifest(tree)?;
    let mut missing: BTreeSet<String> = agents
        .iter()
        .map(|agent| agent.program())
        .filter(|path| !tree.join(path).is_file())
        .collect();
    for component in chosen(&manifest.components, agents) {
        let target = component.content.target();
        let path = tree.join(relative(Path::new(target))?);
        let present = match component.content {
            ContentKind::Tree { .. } => path.is_dir(),
            ContentKind::Member { .. } | ContentKind::File { .. } => path.is_file(),
        };
        if !present {
            missing.insert(target.to_owned());
        }
    }
    Ok(missing.into_iter().collect())
}

pub fn remove_others(tree: &Path, agents: &[Agent]) -> anyhow::Result<()> {
    for component in manifest(tree)?.components {
        if !belongs_to(&component, agents) {
            let target = component.content.target();
            remove_if_present(&tree.join(relative(Path::new(target))?))
                .with_context(|| format!("cannot remove {target}"))?;
        }
    }
    Ok(())
}
