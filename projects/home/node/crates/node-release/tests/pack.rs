use std::io::Cursor;

use node_release::bundle::Product;
use node_release::bundle::archive::unpack;
use node_testing::workshop::Workshop;
use serde_json::{Value, json};

const PRODUCT: Product = Product {
    name: "node-bundle",
    programs: &["node-admin", "hub-guard", "t3-adapter"],
    server: "t3/t3",
    versions: "/opt/node/versions",
    incoming: "/var/lib/node/incoming",
};

#[test]
fn a_bundle_has_only_own_programs_and_is_reproducible() {
    let workshop = Workshop::new(&PRODUCT);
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
    unpack(Cursor::new(first), &target).expect("unpack");
    for program in PRODUCT.programs {
        let path = target.join("bin").join(program);
        assert_eq!(&std::fs::read_to_string(path).expect("read"), program);
    }
    assert!(!target.join("bin/claude").exists());
}

#[test]
fn a_bundle_without_guard_or_adapter_is_not_built() {
    let workshop = Workshop::new(&PRODUCT);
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
fn installed_nodes_can_read_the_manifest_of_a_newer_bundle() {
    let workshop = Workshop::new(&PRODUCT);
    let bundle = std::fs::read(workshop.pack("0.1.2").expect("pack")).expect("read");
    let target = workshop.directory.path().join("unpacked");
    std::fs::create_dir(&target).expect("create");
    unpack(Cursor::new(bundle), &target).expect("unpack");
    let text = std::fs::read(target.join("manifest.json")).expect("manifest");
    let manifest: Value = serde_json::from_slice(&text).expect("JSON");
    let item = |index: usize, content: Value| {
        let component = &workshop.components[index];
        json!({
            "name": component.name,
            "version": "1",
            "url": component.url,
            "sha256": component.sha256,
            "content": content,
        })
    };
    let expected = json!({"version": "0.1.2", "components": [
        item(0, json!({"tree": {"strip": "t3-1", "into": "t3"}})),
        item(1, json!({"file": {"into": "bin/claude"}})),
        item(2, json!({"member": {"member": "codex-linux", "into": "bin/codex"}})),
        item(3, json!({"member": {"member": "host-linux", "into": "bin/codex-code-mode-host"}})),
    ]});
    assert_eq!(manifest, expected);
}
