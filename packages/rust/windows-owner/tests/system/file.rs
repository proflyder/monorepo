use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;
use windows_owner::Sid;
use windows_owner::file::{
    AccessError, check_private_directory, create_private, create_private_directory, open_private,
    open_private_at_end, sync_directory,
};
use windows_owner::process::own_sid;

pub fn private_directory() -> (TempDir, PathBuf) {
    let parent = tempfile::tempdir().expect("directory");
    let path = parent.path().join("private");
    create_private_directory(&path).expect("private directory");
    (parent, path)
}

fn is_private(path: &Path) -> bool {
    match open_private(path, own_sid().expect("own")) {
        Ok(_) => true,
        Err(AccessError::Insecure(_)) => false,
        Err(AccessError::Io(error)) => panic!("{error}"),
    }
}

fn grant(path: &Path, rule: &str) {
    let changed = Command::new("icacls")
        .arg(path)
        .args(["/grant", rule])
        .output();
    assert!(changed.expect("icacls").status.success());
}

#[test]
fn a_new_file_is_only_for_its_owner() {
    let (_parent, directory) = private_directory();
    let own = own_sid().expect("own");
    check_private_directory(&directory, own).expect("directory");
    let path = directory.join("key");
    create_private(&path)
        .expect("file")
        .write_all(b"key")
        .expect("write");
    assert!(create_private(&path).is_err());
    let mut content = String::new();
    let mut file = open_private(&path, own).expect("open");
    file.read_to_string(&mut content).expect("read");
    assert_eq!(content, "key");
    assert!(open_private(&path, Sid::LOCAL_SYSTEM).is_err());
    assert!(check_private_directory(&directory, Sid::LOCAL_SYSTEM).is_err());
    std::fs::write(directory.join("inherited"), "").expect("write");
    sync_directory(&directory).expect("sync");
}

#[test]
fn access_of_everyone_is_noticed() {
    let (_parent, directory) = private_directory();
    let path = directory.join("key");
    create_private(&path).expect("file");
    assert!(is_private(&path));
    grant(&path, "*S-1-1-0:R");
    assert!(!is_private(&path));
    assert!(open_private_at_end(&path).is_err());
    grant(&directory, "*S-1-1-0:R");
    let own = own_sid().expect("own");
    assert!(check_private_directory(&directory, own).is_err());
}

#[test]
fn a_second_name_or_a_directory_is_no_private_file() {
    let (_parent, directory) = private_directory();
    let path = directory.join("key");
    create_private(&path).expect("file");
    std::fs::hard_link(&path, directory.join("second")).expect("link");
    assert!(!is_private(&path));
    assert!(!is_private(&directory));
    let link = directory.join("junction");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/j"])
        .args([&link, &directory])
        .output();
    assert!(made.expect("mklink").status.success());
    assert!(check_private_directory(&link, own_sid().expect("own")).is_err());
}

#[test]
fn a_file_is_written_at_its_end_and_can_be_cut() {
    let (_parent, directory) = private_directory();
    let path = directory.join("log");
    for part in ["one ", "two "] {
        let mut file = open_private_at_end(&path).expect("open");
        file.write_all(part.as_bytes()).expect("write");
    }
    let mut file = open_private_at_end(&path).expect("open");
    file.set_len(4).expect("cut");
    file.seek(SeekFrom::End(0)).expect("seek");
    file.write_all(b"three").expect("write");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "one three");
}
