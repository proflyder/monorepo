use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
};
use std::path::Path;

use anyhow::ensure;
use node_release::root::Root;
use node_release::system::{remove_if_present, replace_link};
use serde_json::{Value, json};

use super::layout::SHELL;
use crate::files::Entry;
use crate::launch::text;
use crate::layout::{COMMAND, NAME, SIGNALS_SOCKET};

const OTHERS: u32 = 0o077;
const LONGEST_SOCKET: usize = 103;

pub const FOLDER_LABEL: &str = "0700";

#[must_use]
pub fn label(mode: u32) -> String {
    format!("{mode:04o}")
}

#[must_use]
pub fn own_entries() -> Vec<Entry> {
    vec![Entry {
        path: SHELL,
        mode: 0o700,
        text: include_str!("../../../templates/zsh").to_owned(),
    }]
}

#[must_use]
pub fn adapter_account() -> Value {
    json!({
        "uid": rustix::process::geteuid().as_raw(),
        "gid": rustix::process::getegid().as_raw(),
    })
}

pub fn check_place(root: &Root) -> anyhow::Result<()> {
    ensure!(
        text(root, SIGNALS_SOCKET).len() <= LONGEST_SOCKET,
        "the path of {} is too long for sockets",
        root.base().display()
    );
    Ok(())
}

pub fn own_folder(folder: &Path) -> io::Result<()> {
    create_directories(folder)?;
    std::fs::set_permissions(folder, Permissions::from_mode(0o700))
}

pub fn create_directories(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

#[must_use]
pub fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.mode(0o600);
    options
}

#[must_use]
pub fn is_closed(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.mode() & OTHERS == 0 && !metadata.is_symlink())
}

pub fn remove_folder(root: &Root) -> anyhow::Result<()> {
    remove_if_present(root.base())?;
    Ok(())
}

pub fn link_command(root: &Root) -> io::Result<()> {
    replace_link(&root.path(COMMAND), &format!("current/bin/{NAME}"))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::files::claim;
    use crate::files::tests::claimed;

    pub fn short_directory() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("hub")
            .tempdir_in("/tmp")
            .expect("directory")
    }

    pub fn assert_removed(root: &Root) {
        assert!(!root.base().exists());
    }

    pub fn close(path: &Path) {
        std::fs::set_permissions(path, Permissions::from_mode(0o600)).expect("mode");
    }

    pub fn open_to_others(path: &Path) {
        std::fs::set_permissions(path, Permissions::from_mode(0o644)).expect("mode");
    }

    #[test]
    fn a_link_or_a_long_path_is_not_taken() {
        let (directory, root) = claimed();
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(root.base(), &link).expect("link");
        assert!(claim(&Root::at(&link)).is_err());
        assert!(claim(&Root::at(&directory.path().join("x".repeat(90)))).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_shell_of_t3_does_not_read_the_profile_of_the_owner() {
        let (directory, root) = claimed();
        crate::files::write(
            &root,
            &node_testing::system::FakeSystem::default(),
            &crate::config::tests::example(),
        )
        .expect("write");
        std::fs::write(directory.path().join(".zprofile"), "export SECRET=1\n").expect("write");
        let mut command =
            crate::process::clean(root.path(SHELL), &["-ilc", "echo \"$PATH:$SECRET\""]);
        command.env("HOME", directory.path());
        let text = node_release::system::complete(&mut command).expect("run");
        assert_eq!(text, format!("{}:\n", crate::environment::system_path()));
    }
}
