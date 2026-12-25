use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use flate2::Compression;
use flate2::write::GzEncoder;
use tar::{Builder, EntryType, Header};

use super::archive::{Hashing, Kind, visit};
use super::components::{Component, ContentKind};
use super::{Included, Manifest, PROGRAMS, file_name};
use crate::version::Version;

pub struct Inputs<'a> {
    pub version: Version,
    pub components: &'a [Component],
    pub downloads: &'a Path,
    pub programs: &'a Path,
}

pub fn pack(inputs: &Inputs<'_>, output: &Path) -> anyhow::Result<PathBuf> {
    let missing: Vec<_> = PROGRAMS
        .iter()
        .copied()
        .filter(|program| !inputs.programs.join(program).is_file())
        .collect();
    ensure!(
        missing.is_empty(),
        "programs are missing: {}",
        missing.join(", ")
    );
    for component in inputs.components {
        let path = inputs.downloads.join(&component.name);
        let digest = Hashing::new(open(&path)?).finish()?;
        ensure!(
            digest == component.sha256,
            "{}: the download has digest {digest}",
            component.name
        );
    }
    let target = output.join(file_name(inputs.version));
    let staged = output.join(".bundle.new");
    let mut writer = Writer::create(&staged)?;
    writer.manifest(inputs)?;
    for program in PROGRAMS {
        let path = inputs.programs.join(program);
        writer.file(&format!("bin/{program}"), true, &path)?;
    }
    for component in inputs.components {
        writer.component(component, &inputs.downloads.join(&component.name))?;
    }
    writer.finish()?;
    std::fs::rename(&staged, &target)?;
    Ok(target)
}

fn open(path: &Path) -> anyhow::Result<BufReader<File>> {
    File::open(path)
        .map(BufReader::new)
        .with_context(|| format!("cannot open {}", path.display()))
}

struct Writer(Builder<GzEncoder<BufWriter<File>>>);

impl Writer {
    fn create(path: &Path) -> anyhow::Result<Self> {
        let file =
            File::create(path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self(Builder::new(GzEncoder::new(
            BufWriter::new(file),
            Compression::fast(),
        ))))
    }

    fn entry(
        &mut self,
        path: &Path,
        executable: bool,
        size: u64,
        contents: impl Read,
    ) -> anyhow::Result<()> {
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_mode(if executable { 0o755 } else { 0o644 });
        header.set_size(size);
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        self.0
            .append_data(&mut header, path, contents)
            .with_context(|| format!("cannot add {}", path.display()))
    }

    fn manifest(&mut self, inputs: &Inputs<'_>) -> anyhow::Result<()> {
        let manifest = Manifest {
            version: inputs.version,
            components: inputs
                .components
                .iter()
                .map(|component| Included {
                    name: component.name.clone(),
                    version: component.version.clone(),
                    sha256: component.sha256.clone(),
                })
                .collect(),
        };
        let text = serde_json::to_vec_pretty(&manifest)?;
        self.entry(
            Path::new("manifest.json"),
            false,
            text.len() as u64,
            text.as_slice(),
        )
    }

    fn file(&mut self, name: &str, executable: bool, source: &Path) -> anyhow::Result<()> {
        let size = source.metadata()?.len();
        self.entry(Path::new(name), executable, size, open(source)?)
    }

    fn component(&mut self, component: &Component, source: &Path) -> anyhow::Result<()> {
        let mut added = 0_usize;
        match &component.content {
            ContentKind::File { into } => {
                self.file(into, true, source)?;
                added += 1;
            }
            ContentKind::Member { member, into } => {
                visit(open(source)?, |path, kind, size, contents| {
                    if path == Path::new(member) && matches!(kind, Kind::File { .. }) {
                        self.entry(Path::new(into), true, size, contents)?;
                        added += 1;
                    }
                    Ok(())
                })?;
                ensure!(added == 1, "{}: {member} is not in it", component.name);
            }
            ContentKind::Tree { strip, into } => {
                visit(open(source)?, |path, kind, size, contents| {
                    let inner = path
                        .strip_prefix(strip)
                        .with_context(|| format!("{} is outside {strip}", path.display()))?;
                    if let Kind::File { executable } = kind {
                        self.entry(&Path::new(into).join(inner), executable, size, contents)?;
                        added += 1;
                    }
                    Ok(())
                })?;
            }
        }
        ensure!(added > 0, "{} is empty", component.name);
        Ok(())
    }

    fn finish(self) -> anyhow::Result<()> {
        let mut file = self.0.into_inner()?.finish()?;
        file.flush()?;
        Ok(file.get_ref().sync_all()?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::archive::tests::archive;
    use super::super::archive::unpack;
    use super::*;

    fn digest(bytes: &[u8]) -> String {
        Hashing::new(bytes).finish().expect("digest")
    }

    pub struct Workshop {
        pub directory: tempfile::TempDir,
        pub components: Vec<Component>,
    }

    impl Workshop {
        pub fn new() -> Self {
            let directory = tempfile::tempdir().expect("directory");
            for name in ["downloads", "programs", "out"] {
                std::fs::create_dir(directory.path().join(name)).expect("create");
            }
            for program in PROGRAMS {
                let path = directory.path().join("programs").join(program);
                std::fs::write(path, program).expect("write");
            }
            let downloads = [
                (
                    "t3",
                    archive(&[
                        ("t3-1", EntryType::Directory, b""),
                        ("t3-1/t3", EntryType::Regular, b"server"),
                        ("t3-1/client/index.html", EntryType::Regular, b"page"),
                    ]),
                    ContentKind::Tree {
                        strip: "t3-1".to_owned(),
                        into: "t3".to_owned(),
                    },
                ),
                (
                    "claude",
                    b"claude".to_vec(),
                    ContentKind::File {
                        into: "bin/claude".to_owned(),
                    },
                ),
                (
                    "codex",
                    archive(&[("codex-linux", EntryType::Regular, b"codex")]),
                    ContentKind::Member {
                        member: "codex-linux".to_owned(),
                        into: "bin/codex".to_owned(),
                    },
                ),
            ];
            let components = downloads
                .into_iter()
                .map(|(name, bytes, content)| {
                    std::fs::write(directory.path().join("downloads").join(name), &bytes)
                        .expect("write");
                    Component {
                        name: name.to_owned(),
                        version: "1".to_owned(),
                        url: String::new(),
                        sha256: digest(&bytes),
                        content,
                    }
                })
                .collect();
            Self {
                directory,
                components,
            }
        }

        pub fn pack(&self, version: &str) -> anyhow::Result<PathBuf> {
            pack(
                &Inputs {
                    version: version.parse().expect("version"),
                    components: &self.components,
                    downloads: &self.directory.path().join("downloads"),
                    programs: &self.directory.path().join("programs"),
                },
                &self.directory.path().join("out"),
            )
        }
    }

    #[test]
    fn a_bundle_has_every_program_and_is_reproducible() {
        let workshop = Workshop::new();
        let bundle = workshop.pack("0.1.2").expect("pack");
        assert_eq!(
            bundle.file_name().expect("name"),
            "node-bundle-0.1.2.tar.gz"
        );
        let first = std::fs::read(&bundle).expect("read");
        workshop.pack("0.1.2").expect("again");
        assert_eq!(first, std::fs::read(&bundle).expect("read"));
        let target = workshop.directory.path().join("unpacked");
        std::fs::create_dir(&target).expect("create");
        unpack(first.as_slice(), &target).expect("unpack");
        for (path, contents) in [
            ("bin/hub-guard", "hub-guard"),
            ("bin/claude", "claude"),
            ("bin/codex", "codex"),
            ("t3/t3", "server"),
            ("t3/client/index.html", "page"),
        ] {
            assert_eq!(
                std::fs::read_to_string(target.join(path)).expect("read"),
                contents
            );
        }
    }

    #[test]
    fn a_bundle_without_guard_or_adapter_is_not_built() {
        let workshop = Workshop::new();
        for program in ["hub-guard", "t3-adapter"] {
            std::fs::remove_file(workshop.directory.path().join("programs").join(program))
                .expect("remove");
        }
        let error = workshop.pack("0.1.2").expect_err("incomplete");
        assert!(error.to_string().contains("hub-guard, t3-adapter"));
        let out = workshop.directory.path().join("out");
        assert_eq!(std::fs::read_dir(out).expect("list").count(), 0);
    }

    #[test]
    fn a_changed_download_is_refused() {
        let workshop = Workshop::new();
        let path = workshop.directory.path().join("downloads/claude");
        std::fs::write(path, "other").expect("write");
        assert!(workshop.pack("0.1.2").is_err());
    }
}
