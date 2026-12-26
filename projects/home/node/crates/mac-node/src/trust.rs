use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::System;

const OTHERS_WRITE: u32 = 0o022;
const CHANGES: &[&str] = &[
    "write",
    "append",
    "delete",
    "delete_child",
    "add_file",
    "add_subdirectory",
    "writeattr",
    "writeextattr",
    "writesecurity",
    "chown",
];

#[derive(Clone, Copy)]
pub struct Trust<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
    pub administrator: u32,
}

impl Trust<'_> {
    pub fn require(&self, absolute: &str) -> anyhow::Result<()> {
        let mut path = String::new();
        self.require_one("/")?;
        for part in absolute.split('/').filter(|part| !part.is_empty()) {
            path.push('/');
            path.push_str(part);
            self.require_one(&path)?;
        }
        Ok(())
    }

    pub fn require_existing(&self, absolute: &str) -> anyhow::Result<()> {
        let mut existing = Path::new(absolute);
        while self
            .root
            .path(&existing.to_string_lossy())
            .symlink_metadata()
            .is_err()
        {
            existing = existing.parent().context("the path has no parent")?;
        }
        self.require(&existing.to_string_lossy())
    }

    fn require_one(&self, absolute: &str) -> anyhow::Result<()> {
        let path = self.root.path(absolute);
        let metadata = path
            .symlink_metadata()
            .with_context(|| format!("cannot look at {absolute}"))?;
        ensure!(
            metadata.uid() == self.administrator,
            "{absolute} does not belong to root"
        );
        if metadata.is_symlink() {
            let target = std::fs::read_link(&path)?;
            ensure!(
                target.is_relative() && !target.to_string_lossy().contains(".."),
                "{absolute} is a link that leaves its folder"
            );
            let parent = Path::new(absolute)
                .parent()
                .context("a link has no parent")?;
            return self.require_one(&parent.join(target).to_string_lossy());
        }
        ensure!(
            metadata.mode() & OTHERS_WRITE == 0,
            "{absolute} can be changed by others than root"
        );
        let listing = self.system.run(
            "/bin/ls",
            &["-lden", path.to_str().context("the path is not text")?],
        )?;
        ensure!(
            !lets_change(&listing),
            "an access list lets others than root change {absolute}"
        );
        Ok(())
    }
}

fn lets_change(listing: &str) -> bool {
    listing
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(" allow "))
        .any(|(_, rights)| {
            rights
                .trim()
                .split(',')
                .any(|right| CHANGES.contains(&right))
        })
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;
    use node_testing::system::FakeSystem;

    fn tree() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path("/a/versions/1/bin")).expect("create");
        std::fs::write(root.path("/a/versions/1/bin/tool"), "tool").expect("write");
        symlink("versions/1", root.path("/a/current")).expect("link");
        (directory, root)
    }

    fn require(root: &Root, path: &str) -> anyhow::Result<()> {
        Trust {
            root,
            system: &FakeSystem::default(),
            administrator: rustix::process::geteuid().as_raw(),
        }
        .require(path)
    }

    fn mode(root: &Root, path: &str, mode: u32) {
        std::fs::set_permissions(root.path(path), Permissions::from_mode(mode)).expect("mode");
    }

    #[test]
    fn every_parent_must_be_closed_for_others() {
        let (_directory, root) = tree();
        assert!(require(&root, "/a/current/bin/tool").is_ok());
        for (path, open) in [
            ("/a", 0o775),
            ("/a/versions", 0o757),
            ("/a/versions/1/bin/tool", 0o777),
        ] {
            let before = root.path(path).metadata().expect("metadata").mode();
            mode(&root, path, open);
            let error = require(&root, "/a/versions/1/bin/tool").expect_err("open");
            assert!(error.to_string().starts_with(path), "{error}");
            mode(&root, path, before & 0o777);
        }
    }

    #[test]
    fn another_owner_and_a_link_to_elsewhere_are_refused() {
        let (_directory, root) = tree();
        let trust = Trust {
            root: &root,
            system: &FakeSystem::default(),
            administrator: rustix::process::geteuid().as_raw() + 1,
        };
        assert!(trust.require("/a").is_err());
        for target in ["/tmp", "../other"] {
            std::fs::remove_file(root.path("/a/current")).expect("remove");
            symlink(target, root.path("/a/current")).expect("link");
            assert!(require(&root, "/a/current").is_err(), "{target}");
        }
    }

    #[test]
    fn a_missing_path_is_judged_by_what_exists() {
        let (_directory, root) = tree();
        let trust = Trust {
            root: &root,
            system: &FakeSystem::default(),
            administrator: rustix::process::geteuid().as_raw(),
        };
        assert!(trust.require_existing("/a/new/folder").is_ok());
        mode(&root, "/a", 0o777);
        assert!(trust.require_existing("/a/new/folder").is_err());
        mode(&root, "/a", 0o755);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_access_list_that_lets_others_write_is_refused() {
        use crate::host::Mac;

        let (_directory, root) = tree();
        let path = root.path("/a/versions");
        let path = path.to_str().expect("text");
        let trust = Trust {
            root: &root,
            system: &Mac,
            administrator: rustix::process::geteuid().as_raw(),
        };
        Mac.run("/bin/chmod", &["+a", "everyone deny delete", path])
            .expect("deny");
        assert!(trust.require("/a/versions/1").is_ok());
        Mac.run("/bin/chmod", &["+a", "everyone allow add_file", path])
            .expect("allow");
        assert!(trust.require("/a/versions/1").is_err());
    }
}
