use std::path::Path;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::{System, replace_file};
use serde_json::json;

use crate::assistant::switch::Switch;
use crate::config::NodeConfig;
use crate::launch::{private_directory, text};
use crate::layout::{
    ADAPTER_STATE, ADAPTERS, APP, ASSISTANT_APP, ASSISTANT_DIRECTORY, BACKUPS, CONFIG,
    GUARD_CONFIG, GUARD_DIRECTORY, GUARD_KEY, GUARD_PROGRAM, GUARD_STATE, LOGS, SOCKETS,
    STATE_DIRECTORY, T3_HOME, TARGETS, TASKS_STATE, TEMPORARY, VERSIONS, installed,
};
use crate::system::files::{adapter_account, check_place, is_closed, own_entries, own_folder};

const OWNER_GRANT_SECONDS: u32 = 8 * 60 * 60;
const VIEWER_GRANT_SECONDS: u32 = 60 * 60;

pub const FOLDERS: &[(&str, &str)] = &[
    (VERSIONS, "programs, the current and the previous version"),
    (STATE_DIRECTORY, "locks and the list of own processes"),
    (GUARD_DIRECTORY, "settings, node key, clients and audit log"),
    (GUARD_STATE, "node key, clients and audit log"),
    (SOCKETS, "sockets between the parts"),
    (ADAPTERS, "socket between guard and adapter"),
    #[cfg(unix)]
    (
        crate::system::layout::SHELL_DIRECTORY,
        "shell that hides the profile from T3",
    ),
    (T3_HOME, "conversations and settings of T3"),
    (ADAPTER_STATE, "state of the adapter"),
    (ASSISTANT_DIRECTORY, "switch and targets of the assistants"),
    (TASKS_STATE, "state of the adapter for assistants"),
    (BACKUPS, "copy of the T3 databases before an update"),
    #[cfg(unix)]
    (
        crate::layout::THREAD_BACKUP,
        "settings and last encrypted copy of T3 threads",
    ),
    (LOGS, "one log per part"),
    (TEMPORARY, "temporary files, emptied at each start"),
];

pub struct Entry {
    pub path: &'static str,
    pub mode: u32,
    pub text: String,
}

pub fn files(config: &NodeConfig, assistant: Switch) -> anyhow::Result<Vec<Entry>> {
    let mut files = vec![
        Entry {
            path: CONFIG,
            mode: 0o600,
            text: config.text()?,
        },
        Entry {
            path: GUARD_CONFIG,
            mode: 0o600,
            text: guard_config(config, assistant)?,
        },
    ];
    files.extend(own_entries());
    Ok(files)
}

fn guard_config(config: &NodeConfig, assistant: Switch) -> anyhow::Result<String> {
    let adapter = |mode: &str| {
        let mut adapter = adapter_account();
        adapter["modes"] = json!([mode]);
        adapter
    };
    let mut value = json!({
        "node_name": config.node,
        "relay_address": config.relay_address,
        "relay_key": config.relay_key,
        "client_relay_address": config.client_relay_address,
        "apps": {APP: {
            "connect": format!("tcp:{}", config.origin()),
            "adapter": adapter("signals"),
            "max_duration_s": {
                "owner": OWNER_GRANT_SECONDS,
                "viewer": VIEWER_GRANT_SECONDS,
            },
        }},
    });
    if assistant == Switch::On {
        value["apps"][ASSISTANT_APP] = json!({
            "adapter": adapter("tasks"),
            "assistant": "until_revoked",
        });
    }
    if let Some(app) = &config.android_app {
        value["android_app"] = json!(app);
    }
    Ok(serde_json::to_string_pretty(&value)? + "\n")
}

pub fn claim(root: &Root) -> anyhow::Result<()> {
    let folder = root.base();
    check_place(root)?;
    match folder.symlink_metadata() {
        Ok(metadata) => ensure!(
            metadata.is_dir() && (root.path(VERSIONS).is_dir() || is_empty(folder)?),
            "{} is there already and does not belong to the hub: move it away",
            folder.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("cannot look at the folder"),
    }
    own_folder(folder)?;
    for path in [VERSIONS, STATE_DIRECTORY] {
        private_directory(&root.path(path))?;
    }
    Ok(())
}

fn is_empty(folder: &Path) -> std::io::Result<bool> {
    Ok(std::fs::read_dir(folder)?.next().is_none())
}

pub fn create_folders(root: &Root) -> anyhow::Result<()> {
    FOLDERS
        .iter()
        .try_for_each(|(path, _)| private_directory(&root.path(path)))
}

pub fn write(root: &Root, system: &dyn System, config: &NodeConfig) -> anyhow::Result<()> {
    create_folders(root)?;
    let guard = installed(root, GUARD_PROGRAM)?.display().to_string();
    for entry in files(config, Switch::read(root)?)? {
        let check = |staged: &Path| match (entry.path, staged.to_str()) {
            (GUARD_CONFIG, Some(staged)) => system
                .run(&guard, &["check-config", "--as-owner", staged])
                .map(drop)
                .map_err(std::io::Error::other),
            _ => Ok(()),
        };
        replace_file(
            &root.path(entry.path),
            entry.text.as_bytes(),
            entry.mode,
            check,
        )
        .with_context(|| format!("cannot write {}", root.path(entry.path).display()))?;
    }
    #[cfg(unix)]
    crate::system::files::link_command(root)?;
    if root.path(GUARD_KEY).symlink_metadata().is_err() {
        system
            .run(&guard, &["init", "--state-dir", &text(root, GUARD_STATE)])
            .context("cannot create the node key")?;
    }
    Ok(())
}

pub fn altered(root: &Root, config: &NodeConfig) -> anyhow::Result<Vec<String>> {
    let mut altered = Vec::new();
    let folders = FOLDERS.iter().map(|&(path, _)| root.path(path));
    altered.extend(
        folders
            .chain([root.base().to_owned(), root.path(GUARD_KEY)])
            .chain(Some(root.path(TARGETS)).filter(|path| path.exists()))
            .filter(|path| !is_closed(path))
            .map(|path| path.display().to_string()),
    );
    for entry in files(config, Switch::read(root)?)? {
        let same = std::fs::read(root.path(entry.path))
            .is_ok_and(|content| content == entry.text.as_bytes());
        if !same || !is_closed(&root.path(entry.path)) {
            altered.push(text(root, entry.path));
        }
    }
    Ok(altered)
}

#[cfg(test)]
pub(crate) mod tests {
    use node_release::version::point_to;
    use node_testing::system::FakeSystem;

    use super::*;
    use crate::config::tests::example;
    use crate::layout::CURRENT;
    use crate::system::files::tests::{open_to_others, short_directory};

    pub fn claimed() -> (tempfile::TempDir, Root) {
        let directory = short_directory();
        let root = Root::at(&directory.path().join("AgentHub"));
        claim(&root).expect("claim");
        let version = "0.1.0".parse().expect("version");
        point_to(&root.path(CURRENT), version).expect("point");
        (directory, root)
    }

    #[test]
    fn everything_is_closed_to_other_accounts() {
        let (_directory, root) = claimed();
        let system = FakeSystem::default();
        write(&root, &system, &example()).expect("write");
        assert!(system.called("check-config --as-owner"));
        assert!(system.called(" init --state-dir"));
        std::fs::write(root.path(GUARD_KEY), "key").expect("key");
        #[cfg(unix)]
        crate::system::files::tests::close(&root.path(GUARD_KEY));
        assert!(altered(&root, &example()).expect("altered").is_empty());
        open_to_others(&root.path(GUARD_CONFIG));
        assert_eq!(altered(&root, &example()).expect("altered").len(), 1);
    }

    #[test]
    fn a_second_run_keeps_the_key() {
        let (_directory, root) = claimed();
        write(&root, &FakeSystem::default(), &example()).expect("write");
        std::fs::write(root.path(GUARD_KEY), "key").expect("key");
        let system = FakeSystem::default();
        write(&root, &system, &example()).expect("again");
        assert!(!system.called(" init "));
    }

    #[test]
    fn settings_the_guard_refuses_do_not_replace_the_old_ones() {
        let (_directory, root) = claimed();
        std::fs::create_dir(root.path(GUARD_DIRECTORY)).expect("create");
        std::fs::write(root.path(GUARD_CONFIG), "old").expect("old");
        assert!(write(&root, &FakeSystem::failing(&["check-config"]), &example()).is_err());
        let kept = std::fs::read(root.path(GUARD_CONFIG)).expect("read");
        assert_eq!(kept, b"old");
    }

    #[test]
    fn a_folder_of_somebody_else_is_not_taken() {
        let (directory, root) = claimed();
        claim(&root).expect("the own folder is taken again");
        let foreign = Root::at(&directory.path().join("foreign"));
        std::fs::create_dir(foreign.base()).expect("create");
        std::fs::write(foreign.path("/notes"), "text").expect("write");
        assert!(claim(&foreign).is_err());
    }

    #[test]
    fn the_guard_offers_one_app_on_loopback() {
        let text = guard_config(&example(), Switch::Off).expect("config");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        let apps = value["apps"].as_object().expect("apps");
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[APP]["connect"], "tcp:127.0.0.1:3783");
        assert_eq!(apps[APP]["adapter"]["modes"], json!(["signals"]));
        assert!(guard_config(&example(), Switch::Ending).expect("config") == text);
    }

    #[test]
    fn an_assistant_gets_an_app_without_a_connection_to_t3() {
        let text = guard_config(&example(), Switch::On).expect("config");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        let app = &value["apps"][ASSISTANT_APP];
        assert_eq!(app["adapter"]["modes"], json!(["tasks"]));
        assert_eq!(app["assistant"], "until_revoked");
        assert!(app.get("connect").is_none() && app.get("max_duration_s").is_none());
    }
}
