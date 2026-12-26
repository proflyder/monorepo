use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::remove_if_present;

use crate::accounts;
use crate::activation::definitions;
use crate::host::Host;
use crate::layout::{CONFIG, OWNER_DIRECTORY, PREFIX, T3_HOME, T3_WORKTREES};
use crate::lifecycle::Lifecycle;
use crate::services::Services;

#[derive(Clone, Copy, Debug, Default)]
pub struct RemovalOptions {
    pub keep_history: bool,
    pub discard_worktrees: bool,
    pub force: bool,
}

pub fn uninstall(node: &Lifecycle<'_>, options: RemovalOptions) -> anyhow::Result<()> {
    let root = node.root;
    ensure!(
        options.keep_history || options.discard_worktrees || worktrees(root)?.is_empty(),
        "{T3_WORKTREES} holds working copies that T3 made for conversations: save your work, then use --discard-worktrees, or use --keep-history"
    );
    if root.path(CONFIG).try_exists()? {
        node.refuse_running_agents(options.force)?;
        node.stop()?;
    }
    for path in definitions(root)? {
        remove_if_present(&root.path(&path)).with_context(|| format!("cannot remove {path}"))?;
    }
    accounts::remove(node.host)?;
    if !options.keep_history {
        return remove_if_present(&root.path(PREFIX)).context("cannot remove the node");
    }
    remove_all_but(root, PREFIX, OWNER_DIRECTORY)?;
    remove_all_but(root, OWNER_DIRECTORY, T3_HOME)
}

fn remove_all_but(root: &Root, folder: &str, kept: &str) -> anyhow::Result<()> {
    let (folder, kept) = (root.path(folder), root.path(kept));
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path != kept {
            remove_if_present(&path)
                .with_context(|| format!("cannot remove {}", path.display()))?;
        }
    }
    Ok(())
}

fn worktrees(root: &Root) -> anyhow::Result<Vec<String>> {
    match std::fs::read_dir(root.path(T3_WORKTREES)) {
        Ok(entries) => entries
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).context("cannot look for working copies"),
    }
}

pub fn leftovers(
    root: &Root,
    host: &dyn Host,
    services: &Services<'_>,
) -> anyhow::Result<Vec<String>> {
    let mut found = definitions(root)?;
    found.extend(accounts::present(host)?);
    if root.path(PREFIX).symlink_metadata().is_ok() {
        found.push(PREFIX.to_owned());
    }
    found.extend(services.loaded());
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::accounts::tests::with_accounts;
    use crate::config::tests::{EXAMPLE, example};
    use crate::health::ServiceHealth;
    use crate::host::tests::FakeHost;
    use crate::layout::{AGENTS, DAEMONS, GUARD_STATE, VERSIONS};
    use crate::services::Service;
    use crate::trust::Trust;

    fn installed() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        for folder in [DAEMONS, AGENTS, VERSIONS, GUARD_STATE, T3_HOME] {
            std::fs::create_dir_all(root.path(folder)).expect("create");
        }
        std::fs::write(root.path(CONFIG), EXAMPLE).expect("config");
        for service in Service::ALL {
            std::fs::write(root.path(&service.file()), "plist").expect("write");
        }
        std::fs::write(root.path("/Library/LaunchDaemons/other.plist"), "other").expect("write");
        (directory, root)
    }

    fn remove(root: &Root, host: &FakeHost, options: RemovalOptions) -> anyhow::Result<()> {
        uninstall(
            &Lifecycle {
                root,
                host,
                trust: Trust {
                    root,
                    system: host,
                    administrator: 0,
                },
                health: &ServiceHealth(host),
                join_pause: Duration::ZERO,
            },
            options,
        )
    }

    fn gone() -> FakeHost {
        FakeHost::failing(&["launchctl print"])
    }

    fn left(root: &Root, host: &FakeHost) -> Vec<String> {
        let owner = example().owner;
        let services = Services {
            system: host,
            owner: &owner,
        };
        leftovers(root, host, &services).expect("leftovers")
    }

    #[test]
    fn an_uninstall_leaves_nothing() {
        let (_directory, root) = installed();
        let host = gone();
        host.answer("-list /Users", "_agentnode 450\n");
        host.answer("-list /Groups", "_agentnode 450\n");
        assert!(left(&root, &host).len() > Service::ALL.len());
        remove(&root, &host, RemovalOptions::default()).expect("uninstall");
        for record in ["/Users/_agentnode", "/Groups/_agentnode"] {
            assert!(host.system.called(&format!("-delete {record}")));
        }
        assert!(left(&root, &gone()).is_empty());
        assert!(root.path("/Library/LaunchDaemons/other.plist").is_file());
        remove(&root, &gone(), RemovalOptions::default()).expect("again");
    }

    #[test]
    fn the_history_stays_only_on_request() {
        let (_directory, root) = installed();
        std::fs::write(root.path(T3_HOME).join("history"), "text").expect("write");
        let options = RemovalOptions {
            keep_history: true,
            ..RemovalOptions::default()
        };
        remove(&root, &gone(), options).expect("uninstall");
        assert!(root.path(T3_HOME).join("history").is_file());
        assert!(!root.path(GUARD_STATE).exists() && !root.path(CONFIG).exists());
        assert_eq!(left(&root, &gone()), [PREFIX]);
    }

    #[test]
    fn working_copies_are_not_lost_by_accident() {
        let (_directory, root) = installed();
        std::fs::create_dir_all(root.path(T3_WORKTREES).join("project")).expect("create");
        assert!(remove(&root, &gone(), RemovalOptions::default()).is_err());
        assert!(root.path(CONFIG).is_file());
        let options = RemovalOptions {
            discard_worktrees: true,
            ..RemovalOptions::default()
        };
        remove(&root, &gone(), options).expect("uninstall");
        assert!(!root.path(PREFIX).exists());
    }

    #[test]
    fn a_loaded_service_is_a_leftover() {
        let (_directory, root) = installed();
        remove(&root, &gone(), RemovalOptions::default()).expect("uninstall");
        let found = left(&root, &with_accounts("", ""));
        assert_eq!(found.len(), Service::ALL.len());
    }
}
