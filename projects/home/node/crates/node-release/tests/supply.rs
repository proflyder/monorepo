use node_release::bundle::Product;
use node_release::bundle::components::ContentKind;
use node_release::bundle::supply::add;
use node_testing::workshop::Workshop;

const PRODUCT: Product = Product {
    name: "node-bundle",
    programs: &["node-admin", "hub-guard", "t3-adapter"],
    server: "t3/t3",
    versions: "/opt/node/versions",
    incoming: "/var/lib/node/incoming",
};

fn supply(workshop: &Workshop) -> anyhow::Result<tempfile::TempDir> {
    let tree = tempfile::tempdir()?;
    std::fs::create_dir(tree.path().join("bin"))?;
    std::fs::write(tree.path().join("bin/hub-guard"), "guard")?;
    add(&workshop.components, &workshop.downloads(), tree.path())?;
    Ok(tree)
}

#[test]
fn every_kind_of_download_gets_its_place() {
    let tree = supply(&Workshop::new(&PRODUCT)).expect("supply");
    for (path, contents) in [
        ("bin/claude", "claude"),
        ("bin/codex", "codex"),
        ("bin/codex-code-mode-host", "helper"),
        ("t3/t3", "server"),
        ("t3/client/index.html", "page"),
    ] {
        let read = std::fs::read_to_string(tree.path().join(path)).expect("read");
        assert_eq!(read, contents);
    }
    assert!(!tree.path().join(".download").exists());
}

#[test]
fn a_changed_or_missing_download_is_refused() {
    let workshop = Workshop::new(&PRODUCT);
    let path = workshop.downloads().join("claude");
    std::fs::write(&path, "other").expect("write");
    assert!(supply(&workshop).is_err());
    std::fs::remove_file(path).expect("remove");
    let error = supply(&workshop).expect_err("missing");
    assert!(error.to_string().contains("https://example.com/1/claude"));
}

#[test]
fn a_component_cannot_leave_the_tree_or_replace_a_program() {
    for into in ["../tool", "/tmp/tool", "bin/hub-guard"] {
        let mut workshop = Workshop::new(&PRODUCT);
        workshop.components[1].content = ContentKind::File {
            into: into.to_owned(),
        };
        assert!(supply(&workshop).is_err(), "{into}");
    }
    let mut workshop = Workshop::new(&PRODUCT);
    workshop.components[1].name = "../downloads/claude".to_owned();
    assert!(supply(&workshop).is_err());
}

#[test]
fn an_archive_without_the_program_is_refused() {
    let mut workshop = Workshop::new(&PRODUCT);
    workshop.components[2].content = ContentKind::Member {
        member: "missing".to_owned(),
        into: "bin/codex".to_owned(),
    };
    assert!(supply(&workshop).is_err());
}
