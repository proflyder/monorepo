use std::io::Read as _;

use node_release::bundle::archive::{Hashing, unpack};
use node_testing::archive::archive;
use tar::EntryType;

#[test]
fn files_and_directories_are_unpacked_without_special_bits() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().expect("directory");
    let bytes = archive(&[
        ("./", EntryType::Directory, b""),
        ("bin", EntryType::Directory, b""),
        ("bin/tool", EntryType::Regular, b"tool"),
        ("deep/er/file", EntryType::Regular, b"file"),
    ]);
    unpack(bytes.as_slice(), directory.path()).expect("unpack");
    let tool = directory.path().join("bin/tool");
    assert_eq!(std::fs::read(&tool).expect("read"), b"tool");
    let mode = tool.metadata().expect("metadata").permissions().mode();
    assert_eq!(mode & 0o7022, 0);
    assert!(directory.path().join("deep/er/file").exists());
}

#[test]
fn dangerous_entries_are_refused() {
    for entry in [
        ("../escape", EntryType::Regular, &b"x"[..]),
        ("/absolute", EntryType::Regular, b"x"),
        ("a/../../b", EntryType::Regular, b"x"),
        ("link", EntryType::Symlink, b""),
        ("hard", EntryType::Link, b""),
        ("pipe", EntryType::Fifo, b""),
        ("device", EntryType::Char, b""),
    ] {
        let parent = tempfile::tempdir().expect("directory");
        let inside = parent.path().join("inside");
        std::fs::create_dir(&inside).expect("create");
        assert!(
            unpack(archive(&[entry]).as_slice(), &inside).is_err(),
            "{}",
            entry.0
        );
        assert_eq!(std::fs::read_dir(&inside).expect("list").count(), 0);
        assert_eq!(std::fs::read_dir(parent.path()).expect("list").count(), 1);
    }
}

#[test]
fn a_file_is_never_written_twice() {
    let directory = tempfile::tempdir().expect("directory");
    let bytes = archive(&[
        ("file", EntryType::Regular, b"one"),
        ("file", EntryType::Regular, b"two"),
    ]);
    assert!(unpack(bytes.as_slice(), directory.path()).is_err());
}

#[test]
fn damaged_archives_are_errors() {
    let good = archive(&[("file", EntryType::Regular, &[7; 4096])]);
    for length in (0..good.len()).step_by(7) {
        let directory = tempfile::tempdir().expect("directory");
        assert!(
            unpack(&good[..length], directory.path()).is_err(),
            "{length}"
        );
    }
}

#[test]
fn the_digest_covers_bytes_after_the_archive() {
    let mut reader = Hashing::new(&b"abc"[..]);
    let mut first = [0];
    reader.read_exact(&mut first).expect("read");
    assert_eq!(
        reader.finish().expect("digest"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
