use std::path::Path;

use node_release::agent::Agent;
use node_release::bundle::Product;
use node_release::bundle::stage::{Source, listed, stage, verify};
use node_release::root::Root;
use node_testing::workshop::{FakeProvenance, Workshop, signed};

const PRODUCT: Product = Product {
    name: "node-bundle",
    programs: &["node-admin", "hub-guard", "t3-adapter"],
    server: "t3/t3",
    versions: "/opt/node/versions",
    incoming: "/var/lib/node/incoming",
};

fn node() -> (tempfile::TempDir, Root) {
    let directory = tempfile::tempdir().expect("directory");
    let root = Root::at(directory.path());
    std::fs::create_dir_all(root.path("/var/lib/node")).expect("create");
    (directory, root)
}

#[test]
fn a_signed_bundle_is_placed_as_a_version() {
    let workshop = Workshop::new(&PRODUCT);
    let bundle = workshop.pack("0.1.2").expect("pack");
    let attestation = signed(&bundle);
    let source = Source {
        product: &PRODUCT,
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
    assert!(!root.path(PRODUCT.incoming).exists());
    assert!(stage(&root, &source, &downloads, &provenance, &Agent::ALL).is_err());
}

#[test]
fn only_chosen_agents_are_demanded_and_stored() {
    let workshop = Workshop::new(&PRODUCT);
    let bundle = workshop.pack("0.1.2").expect("pack");
    let attestation = signed(&bundle);
    let source = Source {
        product: &PRODUCT,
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
    let workshop = Workshop::new(&PRODUCT);
    let bundle = workshop.pack("0.1.2").expect("pack");
    let attestation = signed(&bundle);
    let (_directory, root) = node();
    let downloads = workshop.downloads();
    let refuse = |bundle: &Path, accepts: bool| {
        let source = Source {
            product: &PRODUCT,
            bundle,
            attestation: &attestation,
        };
        let provenance = FakeProvenance { accepts };
        assert!(stage(&root, &source, &downloads, &provenance, &Agent::ALL).is_err());
        assert!(
            !root.path("/opt/node").exists() || {
                std::fs::read_dir(root.path(PRODUCT.versions))
                    .expect("list")
                    .next()
                    .is_none()
            }
        );
        assert!(!root.path(PRODUCT.incoming).exists());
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
