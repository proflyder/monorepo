#![cfg(windows)]

use hub_identity::account::own_account;
use hub_identity::entropy::SystemEntropy;
use hub_identity::file::{
    FileError, Trusted, check_private_directory, check_shared_directory, create_private,
    create_private_directory, open_append, read_private, read_trusted, remove, replace_private,
};
use hub_identity::node_key::{FileNodeKey, NodeKeyError};
use hub_identity::signer::Signer as _;

#[test]
fn a_node_key_is_private_and_survives_a_restart() {
    let parent = tempfile::tempdir().expect("directory");
    let directory = parent.path().join("state");
    create_private_directory(&directory).expect("created");
    check_private_directory(&directory).expect("private");
    check_shared_directory(&directory).expect("private");
    let path = directory.join("node.key");
    let created = FileNodeKey::create(&path, &SystemEntropy).expect("created");
    let loaded = FileNodeKey::load(&path).expect("loaded");
    assert_eq!(loaded.public_key(), created.public_key());
    assert!(matches!(
        FileNodeKey::create(&path, &SystemEntropy),
        Err(NodeKeyError::File(FileError::Exists(_)))
    ));
    std::fs::hard_link(&path, directory.join("second")).expect("link");
    assert!(matches!(
        FileNodeKey::load(&path),
        Err(NodeKeyError::File(FileError::Insecure { .. }))
    ));
}

#[test]
fn a_file_or_directory_with_inherited_access_is_refused() {
    let parent = tempfile::tempdir().expect("directory");
    let open = parent.path().join("open");
    std::fs::create_dir(&open).expect("created");
    let opened = std::process::Command::new("icacls")
        .arg(&open)
        .args(["/grant", "*S-1-1-0:(OI)(CI)R"])
        .output();
    assert!(opened.expect("icacls").status.success());
    let path = open.join("guard.yaml");
    std::fs::write(&path, "content").expect("write");
    assert!(read_private(&path, 100).is_err());
    assert!(open_append(&path).is_err());
    assert!(check_private_directory(&open).is_err());
    remove(&path).expect("removed");
    create_private(&path, b"content").expect("file");
    assert_eq!(read_private(&path, 100).expect("read"), b"content");
    let own = Trusted::User(own_account().expect("account"));
    assert!(read_trusted(&path, 100, own).is_err());
}

#[test]
fn a_replacement_works_while_the_file_is_open() {
    let parent = tempfile::tempdir().expect("directory");
    let directory = parent.path().join("state");
    create_private_directory(&directory).expect("created");
    let path = directory.join("clients.json");
    create_private(&path, b"old").expect("file");
    let reader = std::fs::File::open(&path).expect("open");
    replace_private(&path, b"new").expect("replaced");
    drop(reader);
    assert_eq!(read_private(&path, 100).expect("read"), b"new");
    assert!(matches!(
        read_private(&path, 2),
        Err(FileError::TooLarge { .. })
    ));
    let own = Trusted::User(own_account().expect("account"));
    assert_eq!(read_trusted(&path, 100, own).expect("read"), b"new");
    assert!(read_trusted(&path, 100, Trusted::Administrator).is_err());
    assert_eq!(std::fs::read_dir(&directory).expect("listing").count(), 1);
}
