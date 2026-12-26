use std::fs::OpenOptions;
use std::io;
use std::path::Path;

use anyhow::ensure;
use node_release::root::Root;
use node_release::system::{create_private_directory, remove_if_present};
use node_release::version::linked;
use serde_json::{Value, json};
use windows_owner::file::{check_private_directory, open_private};
use windows_owner::process::own_sid;

use super::config::is_plain;
use crate::files::Entry;
use crate::layout::{COMMAND, CURRENT, VERSIONS};

pub const FOLDER_LABEL: &str = "private";

#[must_use]
pub const fn label(_: u32) -> &'static str {
    FOLDER_LABEL
}

#[must_use]
pub fn own_entries() -> Vec<Entry> {
    vec![Entry {
        path: COMMAND,
        mode: 0o700,
        text: include_str!("../../../templates/hub.cmd").replace('\n', "\r\n"),
    }]
}

#[must_use]
pub fn adapter_account() -> Value {
    json!({})
}

pub fn check_place(root: &Root) -> anyhow::Result<()> {
    ensure!(
        is_plain(root.base()),
        "{} is not a folder on a drive of this PC",
        root.base().display()
    );
    Ok(())
}

pub fn own_folder(folder: &Path) -> io::Result<()> {
    if folder.exists() {
        if is_closed(folder) {
            return Ok(());
        }
        std::fs::remove_dir(folder)?;
    }
    create_private_directory(folder)
}

pub fn create_directories(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

#[must_use]
pub fn private() -> OpenOptions {
    OpenOptions::new()
}

#[must_use]
pub fn is_closed(path: &Path) -> bool {
    own_sid().is_ok_and(|owner| {
        if path.is_dir() {
            check_private_directory(path, owner).is_ok()
        } else {
            open_private(path, owner).is_ok()
        }
    })
}

pub fn remove_folder(root: &Root) -> anyhow::Result<()> {
    let versions = root.path(VERSIONS);
    let current = linked(&root.path(CURRENT))?.map(|version| versions.join(version.to_string()));
    let kept = [root.path(CURRENT), root.path(COMMAND), versions.clone()];
    for folder in [root.base(), &versions] {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if !kept.contains(&path) && current.as_ref() != Some(&path) {
                remove_if_present(&path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use std::process::Command;

    use super::*;
    use crate::files::claim;
    use crate::files::tests::claimed;

    pub fn short_directory() -> tempfile::TempDir {
        tempfile::tempdir().expect("directory")
    }

    pub fn assert_removed(root: &Root) {
        let names = |folder: &Path| {
            let entries = std::fs::read_dir(folder).expect("list");
            let mut names: Vec<_> = entries
                .map(|entry| entry.expect("entry").file_name())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(root.base()), ["current", "hub.cmd", "versions"]);
        assert_eq!(names(&root.path(VERSIONS)), ["0.1.0"]);
    }

    pub fn open_to_others(path: &Path) {
        let status = Command::new("icacls")
            .arg(path)
            .args(["/grant", "*S-1-1-0:R", "/q"])
            .status();
        assert!(status.expect("icacls").success());
    }

    #[test]
    fn an_open_folder_is_taken_only_when_it_is_empty() {
        let directory = short_directory();
        let root = Root::at(&directory.path().join("AgentHub"));
        std::fs::create_dir(root.base()).expect("create");
        open_to_others(root.base());
        assert!(!is_closed(root.base()));
        claim(&root).expect("empty");
        assert!(is_closed(root.base()));
        open_to_others(root.base());
        assert!(claim(&root).is_err());
    }

    #[test]
    fn everything_new_in_the_folder_is_closed() {
        let (_directory, root) = claimed();
        std::fs::create_dir_all(root.path("/a/b")).expect("create");
        std::fs::write(root.path("/a/b/file"), "text").expect("write");
        for path in ["/a", "/a/b", "/a/b/file"] {
            assert!(is_closed(&root.path(path)), "{path}");
        }
    }

    #[test]
    fn a_share_is_not_a_place_for_the_node() {
        assert!(check_place(&Root::at(Path::new(r"\\server\share\AgentHub"))).is_err());
    }
}
