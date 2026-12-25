#![cfg(unix)]

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::Path;

use hub_identity::entropy::{Entropy, NoEntropy, SystemEntropy};
use hub_identity::file::{
    FileError, Trusted, check_private_directory, check_shared_directory, create_private,
    open_append, read_private, read_trusted, remove, replace_private,
};
use hub_identity::node_key::{FileNodeKey, NodeKeyError};
use hub_identity::signer::Signer as _;

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).expect("metadata").mode() & 0o777
}

struct NoRandomness;

impl Entropy for NoRandomness {
    fn fill(&self, _bytes: &mut [u8]) -> Result<(), NoEntropy> {
        Err(NoEntropy)
    }
}

#[test]
fn a_node_key_is_private_and_survives_a_restart() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("node.key");
    let created = FileNodeKey::create(&path, &SystemEntropy).expect("created");
    assert_eq!(mode(&path), 0o600);
    let loaded = FileNodeKey::load(&path).expect("loaded");
    assert_eq!(loaded.public_key(), created.public_key());
    assert!(loaded.sign_der(b"message").is_ok());
    assert!(!format!("{loaded:?}").contains("signing"));
    assert!(matches!(
        FileNodeKey::create(&path, &SystemEntropy),
        Err(NodeKeyError::File(FileError::Exists(_)))
    ));
}

#[test]
fn a_missing_damaged_or_readable_key_is_refused() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("node.key");
    assert!(matches!(
        FileNodeKey::load(&path),
        Err(NodeKeyError::File(FileError::Missing(_)))
    ));
    assert!(matches!(
        FileNodeKey::create(&path, &NoRandomness),
        Err(NodeKeyError::Entropy(NoEntropy))
    ));
    create_private(&path, b"not a key").expect("file");
    assert!(matches!(
        FileNodeKey::load(&path),
        Err(NodeKeyError::Format)
    ));
    replace_private(&path, &[0; 2000]).expect("file");
    assert!(matches!(
        FileNodeKey::load(&path),
        Err(NodeKeyError::File(FileError::TooLarge { .. }))
    ));
    remove(&path).expect("removed");
    FileNodeKey::create(&path, &SystemEntropy).expect("created");
    for readable in [0o640, 0o604, 0o620] {
        set_mode(&path, readable);
        assert!(matches!(
            FileNodeKey::load(&path),
            Err(NodeKeyError::File(FileError::Insecure { .. }))
        ));
    }
}

#[test]
fn a_link_does_not_stand_in_for_a_protected_file() {
    let directory = tempfile::tempdir().expect("directory");
    let (target, link) = (directory.path().join("real"), directory.path().join("link"));
    create_private(&target, b"content").expect("file");
    symlink(&target, &link).expect("link");
    assert!(read_private(&link, 100).is_err());
    assert!(open_append(&link).is_err());
    assert!(matches!(
        create_private(&link, b""),
        Err(FileError::Exists(_))
    ));
}

#[test]
fn a_trusted_file_has_one_writer_and_so_does_its_directory() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("guard.yaml");
    create_private(&path, b"content").expect("file");
    let own = Trusted::User(std::fs::metadata(&path).expect("metadata").uid());
    set_mode(&path, 0o644);
    assert_eq!(read_trusted(&path, 100, own).expect("read"), b"content");
    assert!(matches!(
        read_trusted(&path, 100, Trusted::User(u32::MAX - 1)),
        Err(FileError::Insecure { .. })
    ));
    set_mode(&path, 0o664);
    assert!(matches!(
        read_trusted(&path, 100, own),
        Err(FileError::Insecure { .. })
    ));
    set_mode(&path, 0o644);
    set_mode(directory.path(), 0o777);
    assert!(matches!(
        read_trusted(&path, 100, own),
        Err(FileError::Insecure { .. })
    ));
    assert!(check_private_directory(directory.path()).is_err());
    set_mode(directory.path(), 0o700);
    assert!(check_private_directory(directory.path()).is_ok());
}

#[test]
fn a_replacement_is_complete_or_leaves_the_old_content() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("clients.json");
    create_private(&path, b"old").expect("file");
    replace_private(&path, b"new").expect("replaced");
    assert_eq!(read_private(&path, 100).expect("read"), b"new");
    assert_eq!(mode(&path), 0o600);
    set_mode(directory.path(), 0o500);
    assert!(replace_private(&path, b"newer").is_err());
    set_mode(directory.path(), 0o700);
    assert_eq!(read_private(&path, 100).expect("read"), b"new");
    assert_eq!(
        std::fs::read_dir(directory.path())
            .expect("listing")
            .count(),
        1
    );
}

#[test]
fn a_shared_directory_is_never_open_to_everyone() {
    let parent = tempfile::tempdir().expect("directory");
    let shared = parent.path().join("adapters");
    assert!(matches!(
        check_shared_directory(&shared),
        Err(FileError::Missing(_))
    ));
    std::fs::create_dir(&shared).expect("created");
    for (mode, accepted) in [(0o700, true), (0o751, true), (0o773, false), (0o777, false)] {
        set_mode(&shared, mode);
        assert_eq!(
            check_shared_directory(&shared).is_ok(),
            accepted,
            "{mode:o}"
        );
    }
    let own_group = std::fs::metadata(&shared).expect("metadata").gid();
    set_mode(&shared, 0o771);
    assert_eq!(
        check_shared_directory(&shared).is_ok(),
        own_group == rustix::process::getegid().as_raw()
    );
    let link = parent.path().join("link");
    symlink(&shared, &link).expect("link");
    assert!(check_shared_directory(&link).is_err());
}
