use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use super::archive::{Hashing, Kind, unpack, visit};
use super::components::{self, Component, chosen};
use super::{Manifest, Product, contents, supply};
use crate::agent::Agent;
use crate::provenance::Provenance;
use crate::root::Root;
use crate::system::remove_if_present;
use crate::version::Version;

const MAX_ATTESTATION: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    pub product: &'a Product,
    pub bundle: &'a Path,
    pub attestation: &'a Path,
}

impl Source<'_> {
    pub fn version(&self) -> anyhow::Result<Version> {
        self.product.version_of(self.name()?).with_context(|| {
            format!(
                "the bundle must be named {}-VERSION.tar.gz",
                self.product.name
            )
        })
    }

    pub fn name(&self) -> anyhow::Result<&str> {
        self.bundle
            .file_name()
            .and_then(|name| name.to_str())
            .context("the bundle has no name")
    }

    pub fn attestation(&self) -> anyhow::Result<Vec<u8>> {
        let size = self
            .attestation
            .metadata()
            .context("cannot read the attestation")?
            .len();
        ensure!(size <= MAX_ATTESTATION, "the attestation is too large");
        std::fs::read(self.attestation).context("cannot read the attestation")
    }
}

pub fn verify(source: &Source<'_>, provenance: &dyn Provenance) -> anyhow::Result<Version> {
    let version = source.version()?;
    let file = File::open(source.bundle).context("cannot open the bundle")?;
    let digest = Hashing::new(file).finish()?;
    provenance.check(source.name()?, &digest, &source.attestation()?)?;
    Ok(version)
}

pub fn listed(bundle: &Path) -> anyhow::Result<Vec<Component>> {
    let mut text = Vec::new();
    let file = File::open(bundle).context("cannot open the bundle")?;
    visit(file, |path, kind, _, contents| {
        if path == Path::new("manifest.json") && matches!(kind, Kind::File { .. }) {
            contents.read_to_end(&mut text)?;
        }
        Ok(())
    })?;
    let manifest: Manifest =
        serde_json::from_slice(&text).context("the manifest does not parse")?;
    components::check(&manifest.components)?;
    Ok(manifest.components)
}

pub fn stage(
    root: &Root,
    source: &Source<'_>,
    downloads: &Path,
    provenance: &dyn Provenance,
    agents: &[Agent],
) -> anyhow::Result<Version> {
    let version = source.version()?;
    with_tree(root, source, downloads, provenance, agents, |tree| {
        let versions = root.path(source.product.versions);
        std::fs::create_dir_all(&versions)?;
        let target = versions.join(version.to_string());
        if target.exists() {
            bail!("version {version} is already on this node");
        }
        std::fs::rename(tree, &target).context("cannot place the new version")
    })?;
    Ok(version)
}

pub fn complete(
    root: &Root,
    source: &Source<'_>,
    downloads: &Path,
    provenance: &dyn Provenance,
    agents: &[Agent],
) -> anyhow::Result<()> {
    let installed = root
        .path(source.product.versions)
        .join(source.version()?.to_string());
    with_tree(root, source, downloads, provenance, agents, |tree| {
        for path in contents::lacking(&installed, agents)? {
            std::fs::rename(tree.join(&path), installed.join(&path))
                .with_context(|| format!("cannot place {path}"))?;
        }
        Ok(())
    })
}

fn with_tree(
    root: &Root,
    source: &Source<'_>,
    downloads: &Path,
    provenance: &dyn Provenance,
    agents: &[Agent],
    place: impl FnOnce(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let incoming = root.path(source.product.incoming);
    remove_if_present(&incoming)?;
    create_private(&incoming)?;
    let placed =
        build_tree(source, downloads, provenance, agents, &incoming).and_then(|tree| place(&tree));
    let removed = remove_if_present(&incoming);
    placed?;
    Ok(removed?)
}

fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    std::fs::DirBuilder::new().mode(0o700).create(path)
}

fn build_tree(
    source: &Source<'_>,
    downloads: &Path,
    provenance: &dyn Provenance,
    agents: &[Agent],
    incoming: &Path,
) -> anyhow::Result<PathBuf> {
    let version = source.version()?;
    let mut copy = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(incoming.join("bundle"))?;
    let mut original = File::open(source.bundle).context("cannot open the bundle")?;
    std::io::copy(&mut original, &mut copy).context("cannot copy the bundle")?;
    copy.seek(SeekFrom::Start(0))?;
    let digest = Hashing::new(&copy).finish()?;
    provenance.check(source.name()?, &digest, &source.attestation()?)?;

    copy.seek(SeekFrom::Start(0))?;
    let tree = incoming.join("tree");
    std::fs::create_dir(&tree)?;
    unpack(&copy, &tree)?;
    let manifest = contents::manifest(&tree)?;
    ensure!(
        manifest.version == version,
        "the manifest is for version {}",
        manifest.version
    );
    supply::add(chosen(&manifest.components, agents), downloads, &tree)?;
    contents::check(&tree, source.product, agents)?;
    set_traversable(&tree)?;
    Ok(tree)
}

fn set_traversable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}
