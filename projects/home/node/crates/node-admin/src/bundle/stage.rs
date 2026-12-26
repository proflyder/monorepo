use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use super::archive::{Hashing, Kind, unpack, visit};
use super::components::{self, Component, chosen};
use super::{Manifest, contents, supply, version_of};
use crate::agent::Agent;
use crate::layout::{INCOMING, Root, VERSIONS};
use crate::provenance::Provenance;
use crate::system::remove_if_present;
use crate::version::Version;

const MAX_ATTESTATION: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    pub bundle: &'a Path,
    pub attestation: &'a Path,
}

impl Source<'_> {
    pub fn version(&self) -> anyhow::Result<Version> {
        version_of(self.name()?).context("the bundle must be named node-bundle-VERSION.tar.gz")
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
        let versions = root.path(VERSIONS);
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
    let installed = root.path(VERSIONS).join(source.version()?.to_string());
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
    let incoming = root.path(INCOMING);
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
    contents::check(&tree, agents)?;
    set_traversable(&tree)?;
    Ok(tree)
}

fn set_traversable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::pack::tests::Workshop;
    use super::*;

    pub struct FakeProvenance {
        pub accepts: bool,
    }

    impl Provenance for FakeProvenance {
        fn check(&self, _: &str, sha256: &str, attestation: &[u8]) -> anyhow::Result<()> {
            ensure!(
                self.accepts && attestation == sha256.as_bytes(),
                "not signed"
            );
            Ok(())
        }
    }

    pub fn signed(bundle: &Path) -> PathBuf {
        let digest = Hashing::new(File::open(bundle).expect("open"))
            .finish()
            .expect("digest");
        let path = bundle.with_extension("attestation");
        std::fs::write(&path, digest).expect("write");
        path
    }

    fn node() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path("/var/lib/node")).expect("create");
        (directory, root)
    }

    #[test]
    fn a_signed_bundle_is_placed_as_a_version() {
        let workshop = Workshop::new();
        let bundle = workshop.pack("0.1.2").expect("pack");
        let attestation = signed(&bundle);
        let source = Source {
            bundle: &bundle,
            attestation: &attestation,
        };
        let (_directory, root) = node();
        let provenance = FakeProvenance { accepts: true };
        assert!(verify(&source, &provenance).is_ok());
        assert_eq!(listed(&bundle).expect("list"), workshop.components);
        let downloads = workshop.downloads();
        stage(&root, &source, &downloads, &provenance, &Agent::ALL).expect("stage");
        assert!(root.path("/opt/node/versions/0.1.2/t3/t3").is_file());
        let claude = root.path("/opt/node/versions/0.1.2/bin/claude");
        assert_eq!(std::fs::read(claude).expect("read"), b"claude");
        assert!(!root.path(INCOMING).exists());
        assert!(stage(&root, &source, &downloads, &provenance, &Agent::ALL).is_err());
    }

    #[test]
    fn only_chosen_agents_are_demanded_and_stored() {
        let workshop = Workshop::new();
        let bundle = workshop.pack("0.1.2").expect("pack");
        let attestation = signed(&bundle);
        let source = Source {
            bundle: &bundle,
            attestation: &attestation,
        };
        let downloads = workshop.downloads();
        let provenance = FakeProvenance { accepts: true };
        let bin = "/opt/node/versions/0.1.2/bin";
        for (agents, unused, stored) in [
            (
                [Agent::Codex],
                &["claude"][..],
                &["codex", "codex-code-mode-host"][..],
            ),
            (
                [Agent::Claude],
                &["codex", "codexcodemodehost"],
                &["claude"],
            ),
        ] {
            let (_directory, root) = node();
            let hidden = tempfile::tempdir().expect("directory");
            for name in unused {
                std::fs::rename(downloads.join(name), hidden.path().join(name)).expect("hide");
            }
            stage(&root, &source, &downloads, &provenance, &agents).expect("stage");
            for name in unused {
                std::fs::rename(hidden.path().join(name), downloads.join(name)).expect("return");
            }
            let mut programs: Vec<_> = std::fs::read_dir(root.path(bin))
                .expect("list")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .into_string()
                        .expect("name")
                })
                .filter(|name| name.starts_with("claude") || name.starts_with("codex"))
                .collect();
            programs.sort();
            assert_eq!(programs, stored);
            assert_eq!(listed(&bundle).expect("list"), workshop.components);
        }
    }

    #[test]
    fn an_unsigned_altered_or_renamed_bundle_leaves_no_trace() {
        let workshop = Workshop::new();
        let bundle = workshop.pack("0.1.2").expect("pack");
        let attestation = signed(&bundle);
        let (_directory, root) = node();
        let downloads = workshop.downloads();
        let refuse = |bundle: &Path, accepts: bool| {
            let source = Source {
                bundle,
                attestation: &attestation,
            };
            let provenance = FakeProvenance { accepts };
            assert!(stage(&root, &source, &downloads, &provenance, &Agent::ALL).is_err());
            assert!(
                !root.path("/opt/node").exists() || {
                    std::fs::read_dir(root.path(VERSIONS))
                        .expect("list")
                        .next()
                        .is_none()
                }
            );
            assert!(!root.path(INCOMING).exists());
        };
        refuse(&bundle, false);
        let renamed = bundle.with_file_name("node-bundle-9.0.0.tar.gz");
        std::fs::copy(&bundle, &renamed).expect("copy");
        refuse(&renamed, true);
        let odd = bundle.with_file_name("bundle.tar.gz");
        std::fs::copy(&bundle, &odd).expect("copy");
        refuse(&odd, true);
        let mut bytes = std::fs::read(&bundle).expect("read");
        bytes.push(0);
        std::fs::write(&bundle, bytes).expect("write");
        refuse(&bundle, true);
    }
}
