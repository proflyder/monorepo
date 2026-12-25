use std::collections::BTreeSet;

use anyhow::{Context, ensure};

use crate::config::NodeConfig;
use crate::instance::Instance;
use crate::layout::{
    CONFIG, CREDENTIALS, FILES, GROUP, GUARD_BINARY, GUARD_GROUP, GUARD_USER, PASSWD, Root,
    SYSUSERS, TMPFILES,
};
use crate::render::{Access, Content, Rendered, UserIds, accounts, files};
use crate::state::State;
use crate::system::{System, remove_if_present, replace_file, replace_link};

pub fn activate(root: &Root, system: &dyn System) -> anyhow::Result<()> {
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let state = State::load(root)?;
    if state.assistant_enabled {
        config.allow_assistant()?;
    }
    let previous = written(root)?;

    for file in accounts() {
        write(root, system, &file)?;
    }
    system.run("systemd-sysusers", &[SYSUSERS])?;
    system.run("systemd-tmpfiles", &["--create", TMPFILES])?;
    create_private(root)?;

    let rendered = files(&config, user_ids(root)?);
    let paths: BTreeSet<String> = rendered
        .iter()
        .chain(&accounts())
        .map(|file| file.path.clone())
        .collect();
    record(root, &previous.union(&paths).cloned().collect())?;
    for file in &rendered {
        write(root, system, file)?;
    }
    for stale in previous.difference(&paths) {
        remove_if_present(&root.path(stale))?;
    }
    record(root, &paths)?;
    restrict_guard(root, system)?;

    system.run("systemctl", &["daemon-reload"])?;
    system.run("systemctl", &["restart", "systemd-journald.service"])?;
    system.run(
        "sysctl",
        &["--quiet", "--load", "/etc/sysctl.d/90-node.conf"],
    )?;
    let mut enabled: Vec<_> = shared_units(&config)
        .into_iter()
        .map(str::to_owned)
        .collect();
    enabled.extend(state.enabled().into_iter().map(Instance::target));
    let mut arguments = vec!["enable", "--quiet"];
    arguments.extend(enabled.iter().map(String::as_str));
    system.run("systemctl", &arguments)?;
    Ok(())
}

#[must_use]
pub fn shared_units(config: &NodeConfig) -> Vec<&'static str> {
    let mut units = vec!["node-firewall.service", "node-guard.service"];
    if config.github_app.is_some() {
        units.push("node-gitcred.socket");
    }
    units
}

pub fn written(root: &Root) -> anyhow::Result<BTreeSet<String>> {
    match std::fs::read(root.path(FILES)) {
        Ok(text) => serde_json::from_slice(&text).context("the list of node files is damaged"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error).context("cannot read the list of node files"),
    }
}

fn record(root: &Root, paths: &BTreeSet<String>) -> anyhow::Result<()> {
    let text = serde_json::to_vec_pretty(paths)?;
    replace_file(&root.path(FILES), &text, 0o600, |_| Ok(()))
        .context("cannot write the list of node files")
}

fn create_private(root: &Root) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.path(CREDENTIALS);
    std::fs::create_dir_all(&path)?;
    Ok(std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(0o700),
    )?)
}

fn write(root: &Root, system: &dyn System, file: &Rendered) -> anyhow::Result<()> {
    let path = root.path(&file.path);
    let context = || format!("cannot write {}", file.path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(context)?;
    }
    match &file.content {
        Content::Mask => replace_link(&path, "/dev/null").with_context(context),
        Content::Text(text) => {
            let group = match file.access {
                Access::Public | Access::Root => 0,
                Access::Group(name) => id_of(root, GROUP, name)?,
            };
            replace_file(&path, text.as_bytes(), file.access.mode(), |staged| {
                system.own(staged, group)
            })
            .with_context(context)
        }
    }
}

fn restrict_guard(root: &Root, system: &dyn System) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let path = root.path(GUARD_BINARY);
    system.own(&path, id_of(root, GROUP, GUARD_GROUP)?)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o750))
        .context("cannot restrict the guard program")
}

fn user_ids(root: &Root) -> anyhow::Result<UserIds> {
    Ok(UserIds {
        guard: id_of(root, PASSWD, GUARD_USER)?,
        owner: id_of(root, PASSWD, Instance::Owner.user())?,
        assistant: id_of(root, PASSWD, Instance::Assistant.user())?,
    })
}

pub fn id_of(root: &Root, database: &str, name: &str) -> anyhow::Result<u32> {
    let text = std::fs::read_to_string(root.path(database))
        .with_context(|| format!("cannot read {database}"))?;
    let id = text
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|fields| fields[0] == name)
        .and_then(|fields| fields.get(2)?.parse().ok())
        .with_context(|| format!("{name} is not in {database}"))?;
    ensure!(id > 0, "{name} must not be root");
    Ok(id)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::tests::EXAMPLE;
    use crate::layout::ACCOUNTS;
    use crate::system::tests::FakeSystem;

    pub fn prepare(root: &Root) {
        for directory in ["/etc/node", "/var/lib/node", "/opt/node/versions/0.1.0/bin"] {
            std::fs::create_dir_all(root.path(directory)).expect("create");
        }
        std::fs::write(root.path(CONFIG), EXAMPLE).expect("config");
        for database in [PASSWD, GROUP] {
            let text: String = ACCOUNTS
                .iter()
                .enumerate()
                .map(|(index, name)| format!("{name}:x:{}:{}::/:\n", 980 + index, 980 + index))
                .collect();
            std::fs::write(root.path(database), text).expect("database");
        }
        std::fs::write(root.path("/opt/node/versions/0.1.0/bin/hub-guard"), "").expect("guard");
        replace_link(
            &root.path("/opt/node/current"),
            root.path("/opt/node/versions/0.1.0")
                .to_str()
                .expect("text"),
        )
        .expect("link");
        State::default().save(root).expect("state");
    }

    #[test]
    fn activation_writes_files_and_removes_stale_ones() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        prepare(&root);
        let stale = "/etc/systemd/system/node-old.service";
        std::fs::create_dir_all(root.path("/etc/systemd/system")).expect("create");
        std::fs::write(root.path(stale), "").expect("write");
        record(&root, &BTreeSet::from([stale.to_owned()])).expect("record");
        let system = FakeSystem::default();
        activate(&root, &system).expect("activate");
        assert!(!root.path(stale).exists());
        assert!(root.path("/etc/systemd/system/node-guard.service").exists());
        assert_eq!(
            std::fs::read_link(root.path("/etc/systemd/system/user@981.service")).expect("mask"),
            std::path::Path::new("/dev/null")
        );
        assert!(!written(&root).expect("files").contains(stale));
        assert!(system.called("enable --quiet node-firewall.service node-guard.service node-gitcred.socket node-owner.target"));
        assert!(!system.called("node-assistant.target"));
        assert!(system.position("systemd-sysusers") < system.position("daemon-reload"));
    }

    #[test]
    fn activation_stops_when_an_account_is_missing() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        prepare(&root);
        std::fs::write(root.path(PASSWD), "root:x:0:0::/:\n").expect("write");
        let system = FakeSystem::default();
        assert!(activate(&root, &system).is_err());
        assert!(!system.called("enable"));
    }

    #[test]
    fn an_enabled_assistant_without_targets_is_not_applied() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        prepare(&root);
        State {
            assistant_enabled: true,
            previous: None,
        }
        .save(&root)
        .expect("state");
        let system = FakeSystem::default();
        let error = activate(&root, &system).expect_err("no targets");
        assert!(error.to_string().contains("assistant.targets"));
        assert!(system.calls.borrow().is_empty());
    }

    #[test]
    fn an_account_with_the_id_of_root_is_refused() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir_all(root.path("/etc")).expect("create");
        std::fs::write(root.path(PASSWD), "node-agent:x:0:0::/:\n").expect("write");
        assert!(id_of(&root, PASSWD, "node-agent").is_err());
    }
}
