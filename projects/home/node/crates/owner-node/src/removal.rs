use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::remove_if_present;

use crate::layout::{T3_WORKTREES, VERSIONS};
use crate::lifecycle::Lifecycle;

#[derive(Clone, Copy, Debug, Default)]
pub struct RemovalOptions {
    pub discard_worktrees: bool,
    pub force: bool,
}

pub fn remove(node: &Lifecycle<'_>, options: RemovalOptions) -> anyhow::Result<()> {
    let root = node.root;
    ensure!(
        root.path(VERSIONS).is_dir() && !root.base().is_symlink(),
        "{} is not a folder of the hub",
        root.base().display()
    );
    ensure!(
        options.discard_worktrees || !has_worktrees(root)?,
        "{} holds working copies that T3 made for conversations: save your work, then use --discard-worktrees",
        root.path(T3_WORKTREES).display()
    );
    node.refuse_running_agents(options.force)?;
    node.control.stop()?;
    remove_if_present(root.base()).context("cannot remove the folder")
}

fn has_worktrees(root: &Root) -> anyhow::Result<bool> {
    match std::fs::read_dir(root.path(T3_WORKTREES)) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("cannot look for working copies"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::tests::Fixture;

    #[test]
    fn the_whole_folder_goes_and_only_after_the_stop() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        mac.control.agents.set(1);
        let forced = RemovalOptions {
            force: true,
            ..RemovalOptions::default()
        };
        assert!(
            mac.run(|node| remove(node, RemovalOptions::default()))
                .is_err()
        );
        mac.run(|node| remove(node, forced)).expect("remove");
        assert_eq!(*mac.control.calls.borrow(), ["stop"]);
        assert!(!mac.root.base().exists());
        assert!(mac.run(|node| remove(node, forced)).is_err());
    }

    #[test]
    fn working_copies_are_not_lost_by_accident() {
        let mac = Fixture::new();
        mac.install("0.1.0").expect("install");
        std::fs::create_dir_all(mac.root.path(T3_WORKTREES).join("project")).expect("create");
        assert!(
            mac.run(|node| remove(node, RemovalOptions::default()))
                .is_err()
        );
        assert!(mac.control.calls.borrow().is_empty());
        let options = RemovalOptions {
            discard_worktrees: true,
            ..RemovalOptions::default()
        };
        mac.run(|node| remove(node, options)).expect("remove");
        assert!(!mac.root.base().exists());
    }

    #[test]
    fn another_folder_is_not_removed() {
        let mac = Fixture::new();
        std::fs::create_dir_all(mac.root.base()).expect("create");
        assert!(
            mac.run(|node| remove(node, RemovalOptions::default()))
                .is_err()
        );
        assert!(mac.root.base().exists());
    }
}
