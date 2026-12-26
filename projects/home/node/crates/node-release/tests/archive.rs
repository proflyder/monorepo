use std::io::{Cursor, Read as _};

use node_release::bundle::archive::{Hashing, unpack};
use node_testing::archive::{archive, zip};
use tar::EntryType;

#[test]
fn files_and_directories_are_unpacked_without_special_bits() {
    let directory = tempfile::tempdir().expect("directory");
    let bytes = archive(&[
        ("./", EntryType::Directory, b""),
        ("bin", EntryType::Directory, b""),
        ("bin/tool", EntryType::Regular, b"tool"),
        ("deep/er/file", EntryType::Regular, b"file"),
    ]);
    unpack(Cursor::new(bytes), directory.path()).expect("unpack");
    let tool = directory.path().join("bin/tool");
    assert_eq!(std::fs::read(&tool).expect("read"), b"tool");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mode = tool.metadata().expect("metadata").permissions().mode();
        assert_eq!(mode & 0o7022, 0);
    }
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
            unpack(Cursor::new(archive(&[entry])), &inside).is_err(),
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
    assert!(unpack(Cursor::new(bytes), directory.path()).is_err());
}

#[test]
fn damaged_archives_are_errors() {
    let good = archive(&[("file", EntryType::Regular, &[7; 4096])]);
    for length in (0..good.len()).step_by(7) {
        let directory = tempfile::tempdir().expect("directory");
        assert!(
            unpack(Cursor::new(&good[..length]), directory.path()).is_err(),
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

#[test]
fn a_zip_is_unpacked_like_a_tar() {
    let directory = tempfile::tempdir().expect("directory");
    let bytes = zip(&[
        ("t3/", None),
        ("t3/t3.exe", Some(&[7; 100_000])),
        ("t3/deep/er/file", Some(b"file")),
    ]);
    unpack(Cursor::new(bytes), directory.path()).expect("unpack");
    let read = |path: &str| std::fs::read(directory.path().join(path)).expect("read");
    assert_eq!(read("t3/t3.exe"), [7; 100_000]);
    assert_eq!(read("t3/deep/er/file"), b"file");
}

const CHECKSUM: usize = 16;

#[test]
fn a_dangerous_or_damaged_zip_is_refused() {
    let refused = |bytes: Vec<u8>, name: &str| {
        let parent = tempfile::tempdir().expect("directory");
        let inside = parent.path().join("inside");
        std::fs::create_dir(&inside).expect("create");
        assert!(unpack(Cursor::new(bytes), &inside).is_err(), "{name}");
        assert_eq!(std::fs::read_dir(parent.path()).expect("list").count(), 1);
    };
    for name in ["../escape", "/absolute", "a/../../b", "..\\escape"] {
        refused(zip(&[(name, Some(b"x"))]), name);
    }
    #[cfg(windows)]
    for name in ["C:/escape", "C:escape", "file:stream"] {
        refused(zip(&[(name, Some(b"x"))]), name);
    }
    let good = zip(&[("file", Some(&[7; 4096]))]);
    refused(good[..good.len() - 1].to_vec(), "short");
    let mut changed = good;
    let listing = changed.windows(4).position(|bytes| bytes == b"PK\x01\x02");
    changed[listing.expect("listing") + CHECKSUM] ^= 1;
    refused(changed, "changed");
}
