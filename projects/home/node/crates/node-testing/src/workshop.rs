use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::ensure;
use node_release::bundle::Product;
use node_release::bundle::archive::Hashing;
use node_release::bundle::components::{Component, ContentKind};
use node_release::bundle::pack::{Inputs, pack};
use node_release::provenance::Provenance;
use tar::EntryType;

use crate::archive::archive;

fn digest(bytes: &[u8]) -> String {
    Hashing::new(bytes).finish().expect("digest")
}

pub struct Workshop {
    product: &'static Product,
    pub directory: tempfile::TempDir,
    pub components: Vec<Component>,
}

impl Workshop {
    pub fn new(product: &'static Product) -> Self {
        let directory = tempfile::tempdir().expect("directory");
        for name in ["downloads", "programs", "out"] {
            std::fs::create_dir(directory.path().join(name)).expect("create");
        }
        for program in product.programs {
            let path = directory.path().join("programs").join(program);
            std::fs::write(path, program).expect("write");
        }
        let server = format!("t3-1/{}", product.server.trim_start_matches("t3/"));
        let downloads = [
            (
                "t3",
                archive(&[
                    ("t3-1", EntryType::Directory, b""),
                    (&server, EntryType::Regular, b"server"),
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
            (
                "codexcodemodehost",
                archive(&[("host-linux", EntryType::Regular, b"helper")]),
                ContentKind::Member {
                    member: "host-linux".to_owned(),
                    into: "bin/codex-code-mode-host".to_owned(),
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
                    url: format!("https://example.com/1/{name}"),
                    sha256: digest(&bytes),
                    content,
                }
            })
            .collect();
        Self {
            product,
            directory,
            components,
        }
    }

    pub fn downloads(&self) -> PathBuf {
        self.directory.path().join("downloads")
    }

    pub fn replace(&mut self, index: usize, bytes: &[u8]) {
        let downloads = self.downloads();
        let component = &mut self.components[index];
        component.sha256 = digest(bytes);
        std::fs::write(downloads.join(&component.name), bytes).expect("write");
    }

    pub fn pack(&self, version: &str) -> anyhow::Result<PathBuf> {
        pack(
            &Inputs {
                product: self.product,
                version: version.parse().expect("version"),
                components: &self.components,
                programs: &self.directory.path().join("programs"),
            },
            &self.directory.path().join("out"),
        )
    }
}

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
