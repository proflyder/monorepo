use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, bail, ensure};

use super::archive::{Hashing, Kind, unpack, visit};
use super::components::{self, Component};
use super::{Manifest, PROGRAMS, supply, version_of};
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
) -> anyhow::Result<Version> {
    let version = source.version()?;
    let incoming = root.path(INCOMING);
    remove_if_present(&incoming)?;
    create_private(&incoming)?;
    let staged = stage_in(root, source, downloads, provenance, version, &incoming);
    let removed = remove_if_present(&incoming);
    staged?;
    removed?;
    Ok(version)
}

fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    std::fs::DirBuilder::new().mode(0o700).create(path)
}

fn stage_in(
    root: &Root,
    source: &Source<'_>,
    downloads: &Path,
    provenance: &dyn Provenance,
    version: Version,
    incoming: &Path,
) -> anyhow::Result<()> {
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
    supply::add(&manifest(&tree, version)?.components, downloads, &tree)?;
    check_tree(&tree)?;
    set_traversable(&tree)?;

    let versions = root.path(VERSIONS);
    std::fs::create_dir_all(&versions)?;
    let target = versions.join(version.to_string());
    if target.exists() {
        bail!("version {version} is already on this node");
    }
    std::fs::rename(&tree, &target).context("cannot place the new version")
}

fn set_traversable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

fn manifest(tree: &Path, version: Version) -> anyhow::Result<Manifest> {
    let text = std::fs::read(tree.join("manifest.json")).context("the bundle has no manifest")?;
    let manifest: Manifest =
        serde_json::from_slice(&text).context("the manifest does not parse")?;
    ensure!(
        manifest.version == version,
        "the manifest is for version {}",
        manifest.version
    );
    components::check(&manifest.components)?;
    Ok(manifest)
}

fn check_tree(tree: &Path) -> anyhow::Result<()> {
    let programs = PROGRAMS.iter().map(|program| format!("bin/{program}"));
    for path in programs.chain(["bin/claude", "bin/codex", "t3/t3"].map(str::to_owned)) {
        ensure!(tree.join(&path).is_file(), "the bundle has no {path}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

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
        stage(&root, &source, &downloads, &provenance).expect("stage");
        assert!(root.path("/opt/node/versions/0.1.2/t3/t3").is_file());
        let claude = root.path("/opt/node/versions/0.1.2/bin/claude");
        assert_eq!(std::fs::read(claude).expect("read"), b"claude");
        assert!(!root.path(INCOMING).exists());
        assert!(stage(&root, &source, &downloads, &provenance).is_err());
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
            assert!(stage(&root, &source, &downloads, &FakeProvenance { accepts }).is_err());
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
