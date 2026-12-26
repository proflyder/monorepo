use anyhow::Context;

use crate::activation::written;
use crate::instance::Instance;
use crate::layout::{
    ACCOUNTS, ATTESTATION_DIRECTORY, CONFIG_DIRECTORY, GROUP, PASSWD, PREFIX, STATE_DIRECTORY,
    UNITS,
};
use crate::lifecycle::Lifecycle;
use node_release::root::Root;
use node_release::system::{System, remove_if_present};

const DIRECTORIES: &[&str] = &[
    PREFIX,
    CONFIG_DIRECTORY,
    "/var/lib/node-guard",
    "/var/lib/node-adapter",
    ATTESTATION_DIRECTORY,
    "/run/node",
    "/run/hub-guard",
    STATE_DIRECTORY,
];
const SHARED_PARENTS: &[&str] = &["/etc/claude-code", "/etc/t3code", "/etc/codex"];
const PROJECTS: &str = "/srv/node";

pub fn uninstall(lifecycle: &Lifecycle<'_>, purge: bool, force: bool) -> anyhow::Result<()> {
    let (root, system) = (lifecycle.root, lifecycle.system);
    lifecycle.refuse_running_agents(force)?;
    lifecycle.stop()?;
    let files = written(root)?;
    let mut arguments = vec!["disable", "--quiet", "--now", "node-firewall.service"];
    arguments.extend(
        files
            .iter()
            .filter_map(|path| path.strip_prefix(UNITS)?.strip_prefix('/'))
            .filter(|unit| {
                unit.starts_with("node-") && !unit.contains('@') && *unit != "node-firewall.service"
            }),
    );
    system.run("systemctl", &arguments)?;
    release_projects(root, system, purge)?;
    for path in &files {
        remove_if_present(&root.path(path)).with_context(|| format!("cannot remove {path}"))?;
    }
    system.run("systemctl", &["daemon-reload"])?;
    if has_table(system) {
        system.run("nft", &["delete", "table", "inet", "node"])?;
    }
    for account in ACCOUNTS {
        if in_database(root, PASSWD, account)? {
            system.run("userdel", &[account])?;
        }
        if in_database(root, GROUP, account)? {
            system.run("groupdel", &[account])?;
        }
    }
    for parent in SHARED_PARENTS {
        let path = root.path(parent);
        if path.is_dir() && std::fs::read_dir(&path)?.next().is_none() {
            std::fs::remove_dir(path)?;
        }
    }
    for directory in DIRECTORIES {
        remove_if_present(&root.path(directory))
            .with_context(|| format!("cannot remove {directory}"))?;
    }
    Ok(())
}

fn release_projects(root: &Root, system: &dyn System, purge: bool) -> anyhow::Result<()> {
    if purge {
        return remove_if_present(&root.path(PROJECTS)).context("cannot remove the projects");
    }
    for instance in Instance::ALL {
        let directory = instance.directory();
        for private in ["home", "backups"] {
            remove_if_present(&root.path(&format!("{directory}/{private}")))
                .with_context(|| format!("cannot remove {private} of {instance}"))?;
        }
        if root.path(&directory).is_dir() {
            system.run(
                "chown",
                &[
                    "--recursive",
                    "--no-dereference",
                    "-P",
                    "root:root",
                    &directory,
                ],
            )?;
        }
    }
    Ok(())
}

pub fn leftovers(root: &Root, system: &dyn System) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for account in ACCOUNTS {
        for database in [PASSWD, GROUP] {
            if in_database(root, database, account)? {
                found.push(format!("{account} in {database}"));
            }
        }
    }
    found.extend(
        DIRECTORIES
            .iter()
            .chain(crate::render::FIXED_PATHS)
            .filter(|path| root.path(path).symlink_metadata().is_ok())
            .map(|&path| path.to_owned()),
    );
    let units = root.path(UNITS);
    if units.is_dir() {
        for entry in std::fs::read_dir(units)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.starts_with("node-") || name.starts_with("user@") {
                found.push(format!("{UNITS}/{name}"));
            }
        }
    }
    if has_table(system) {
        found.push("firewall table inet node".to_owned());
    }
    Ok(found)
}

fn has_table(system: &dyn System) -> bool {
    system
        .run("nft", &["list", "table", "inet", "node"])
        .is_ok()
}

fn in_database(root: &Root, database: &str, name: &str) -> anyhow::Result<bool> {
    let text = std::fs::read_to_string(root.path(database))
        .with_context(|| format!("cannot read {database}"))?;
    Ok(text
        .lines()
        .any(|line| line.split(':').next() == Some(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activation::activate;
    use crate::activation::tests::prepare;
    use crate::agents::Agents;
    use crate::health::Health;
    use node_testing::system::FakeSystem;

    struct Idle(usize);

    impl Agents for Idle {
        fn running(&self, _: &[Instance]) -> anyhow::Result<usize> {
            Ok(self.0)
        }
    }

    impl Health for Idle {
        fn check(&self, _: &[Instance]) -> anyhow::Result<()> {
            Ok(())
        }
    }

    fn node() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        prepare(&root);
        activate(&root, &FakeSystem::default()).expect("activate");
        for path in ["home", "projects/one", "backups"] {
            std::fs::create_dir_all(root.path(&format!("/srv/node/owner/{path}"))).expect("create");
        }
        (directory, root)
    }

    fn remove(root: &Root, system: &FakeSystem, purge: bool, running: usize) -> anyhow::Result<()> {
        let idle = Idle(running);
        let lifecycle = Lifecycle {
            root,
            system,
            agents: &idle,
            health: &idle,
        };
        uninstall(&lifecycle, purge, false)
    }

    #[test]
    fn only_projects_stay() {
        let (_directory, root) = node();
        let system = FakeSystem::failing(&["nft list"]);
        remove(&root, &system, false, 0).expect("uninstall");
        assert!(root.path("/srv/node/owner/projects/one").is_dir());
        assert!(!root.path("/srv/node/owner/home").exists());
        assert!(!root.path("/srv/node/owner/backups").exists());
        assert!(system.called("stop") && system.called("node-pairing-owner@*.service"));
        assert!(!system.called("@.service"));
        for account in ACCOUNTS {
            assert!(system.called(&format!("userdel {account}")));
        }
        for database in [PASSWD, GROUP] {
            std::fs::write(root.path(database), "root:x:0:0::/:\n").expect("write");
        }
        assert_eq!(leftovers(&root, &system).expect("list"), [""; 0]);
    }

    #[test]
    fn a_purge_removes_projects() {
        let (_directory, root) = node();
        remove(&root, &FakeSystem::default(), true, 0).expect("uninstall");
        assert!(!root.path(PROJECTS).exists());
    }

    #[test]
    fn running_agents_stop_the_removal() {
        let (_directory, root) = node();
        let system = FakeSystem::default();
        assert!(remove(&root, &system, true, 1).is_err());
        assert!(system.calls.borrow().is_empty());
        assert!(root.path(PROJECTS).exists());
    }

    #[test]
    fn an_installed_node_is_all_leftovers() {
        let (_directory, root) = node();
        let found = leftovers(&root, &FakeSystem::default()).expect("list");
        for part in [
            "node-guard in /etc/passwd",
            "/etc/node",
            "/etc/codex/config.toml",
            "node-t3-owner.service",
            "user@981.service",
            "firewall table",
        ] {
            assert!(found.iter().any(|item| item.contains(part)), "{part}");
        }
    }

    #[test]
    fn every_written_file_is_known_to_the_leftover_check() {
        let (_directory, root) = node();
        for path in written(&root).expect("files") {
            let known = path.starts_with(UNITS)
                || DIRECTORIES
                    .iter()
                    .any(|directory| path.starts_with(&format!("{directory}/")))
                || crate::render::FIXED_PATHS.contains(&path.as_str());
            assert!(known, "{path}");
        }
    }
}
