use std::fs::Permissions;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::{System, replace_file, replace_link};
use serde_json::json;

use crate::config::NodeConfig;
use crate::launch::{private_directory, text};
use crate::layout::{
    ADAPTER_STATE, ADAPTERS, APP, BACKUPS, COMMAND, CONFIG, GUARD_CONFIG, GUARD_DIRECTORY,
    GUARD_KEY, GUARD_PROGRAM, GUARD_STATE, LOGS, NAME, SHELL, SHELL_DIRECTORY, SIGNALS_SOCKET,
    SOCKETS, STATE_DIRECTORY, T3_HOME, TEMPORARY, VERSIONS,
};

const OWNER_GRANT_SECONDS: u32 = 8 * 60 * 60;
const VIEWER_GRANT_SECONDS: u32 = 60 * 60;
const OTHERS: u32 = 0o077;
const LONGEST_SOCKET: usize = 103;

pub const FOLDERS: &[(&str, &str)] = &[
    (VERSIONS, "programs, the current and the previous version"),
    (STATE_DIRECTORY, "locks and the list of own processes"),
    (GUARD_DIRECTORY, "settings, node key, clients and audit log"),
    (GUARD_STATE, "node key, clients and audit log"),
    (SOCKETS, "sockets between the parts"),
    (ADAPTERS, "socket between guard and adapter"),
    (SHELL_DIRECTORY, "shell that hides the profile from T3"),
    (T3_HOME, "conversations and settings of T3"),
    (ADAPTER_STATE, "state of the adapter"),
    (BACKUPS, "copy of the T3 databases before an update"),
    (LOGS, "one log per part"),
    (TEMPORARY, "temporary files, emptied at each start"),
];

pub struct Entry {
    pub path: &'static str,
    pub mode: u32,
    pub text: String,
}

pub fn files(config: &NodeConfig) -> anyhow::Result<Vec<Entry>> {
    Ok(vec![
        Entry {
            path: CONFIG,
            mode: 0o600,
            text: config.text()?,
        },
        Entry {
            path: GUARD_CONFIG,
            mode: 0o600,
            text: guard_config(config)?,
        },
        Entry {
            path: SHELL,
            mode: 0o700,
            text: include_str!("../templates/zsh").to_owned(),
        },
    ])
}

fn guard_config(config: &NodeConfig) -> anyhow::Result<String> {
    let mut value = json!({
        "node_name": config.node,
        "relay_address": config.relay_address,
        "relay_key": config.relay_key,
        "client_relay_address": config.client_relay_address,
        "apps": {APP: {
            "connect": format!("tcp:{}", config.origin()),
            "adapter": {
                "uid": rustix::process::geteuid().as_raw(),
                "gid": rustix::process::getegid().as_raw(),
                "modes": ["signals"],
            },
            "max_duration_s": {
                "owner": OWNER_GRANT_SECONDS,
                "viewer": VIEWER_GRANT_SECONDS,
            },
        }},
    });
    if let Some(app) = &config.android_app {
        value["android_app"] = json!(app);
    }
    Ok(serde_json::to_string_pretty(&value)? + "\n")
}

pub fn claim(root: &Root) -> anyhow::Result<()> {
    let folder = root.base();
    ensure!(
        text(root, SIGNALS_SOCKET).len() <= LONGEST_SOCKET,
        "the path of {} is too long for sockets",
        folder.display()
    );
    match folder.symlink_metadata() {
        Ok(metadata) => ensure!(
            metadata.is_dir() && (root.path(VERSIONS).is_dir() || is_empty(folder)?),
            "{} is there already and does not belong to the hub: move it away",
            folder.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("cannot look at the folder"),
    }
    private_directory(folder)?;
    std::fs::set_permissions(folder, Permissions::from_mode(0o700))?;
    for path in [VERSIONS, STATE_DIRECTORY] {
        private_directory(&root.path(path))?;
    }
    Ok(())
}

fn is_empty(folder: &Path) -> std::io::Result<bool> {
    Ok(std::fs::read_dir(folder)?.next().is_none())
}

pub fn write(root: &Root, system: &dyn System, config: &NodeConfig) -> anyhow::Result<()> {
    for (path, _) in FOLDERS {
        private_directory(&root.path(path))?;
    }
    let guard = text(root, GUARD_PROGRAM);
    for entry in files(config)? {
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
    replace_link(&root.path(COMMAND), &format!("current/bin/{NAME}"))?;
    if root.path(GUARD_KEY).symlink_metadata().is_err() {
        system
            .run(&guard, &["init", "--state-dir", &text(root, GUARD_STATE)])
            .context("cannot create the node key")?;
    }
    Ok(())
}

pub fn altered(root: &Root, config: &NodeConfig) -> anyhow::Result<Vec<String>> {
    let mut altered = Vec::new();
    let closed = |path: &Path| {
        path.symlink_metadata()
            .is_ok_and(|metadata| metadata.mode() & OTHERS == 0 && !metadata.is_symlink())
    };
    let folders = FOLDERS.iter().map(|&(path, _)| root.path(path));
    altered.extend(
        folders
            .chain([root.base().to_owned(), root.path(GUARD_KEY)])
            .filter(|path| !closed(path))
            .map(|path| path.display().to_string()),
    );
    for entry in files(config)? {
        let same = std::fs::read(root.path(entry.path))
            .is_ok_and(|content| content == entry.text.as_bytes());
        if !same || !closed(&root.path(entry.path)) {
            altered.push(text(root, entry.path));
        }
    }
    Ok(altered)
}

#[cfg(test)]
mod tests {
    use node_testing::system::FakeSystem;

    use super::*;
    use crate::config::tests::example;

    fn claimed() -> (tempfile::TempDir, Root) {
        let directory = tempfile::Builder::new()
            .prefix("hub")
            .tempdir_in("/tmp")
            .expect("directory");
        let root = Root::at(&directory.path().join("AgentHub"));
        claim(&root).expect("claim");
        (directory, root)
    }

    #[test]
    fn everything_is_closed_to_other_accounts() {
        let (_directory, root) = claimed();
        let system = FakeSystem::default();
        write(&root, &system, &example()).expect("write");
        assert!(system.called("check-config --as-owner"));
        assert!(system.called("hub-guard init --state-dir"));
        std::fs::write(root.path(GUARD_KEY), "key").expect("key");
        std::fs::set_permissions(root.path(GUARD_KEY), Permissions::from_mode(0o600))
            .expect("mode");
        assert!(altered(&root, &example()).expect("altered").is_empty());
        std::fs::set_permissions(root.path(GUARD_CONFIG), Permissions::from_mode(0o644))
            .expect("mode");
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
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(root.base(), &link).expect("link");
        assert!(claim(&Root::at(&link)).is_err());
        assert!(claim(&Root::at(&directory.path().join("x".repeat(90)))).is_err());
    }

    #[test]
    fn the_guard_offers_one_app_on_loopback() {
        let text = guard_config(&example()).expect("config");
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        let apps = value["apps"].as_object().expect("apps");
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[APP]["connect"], "tcp:127.0.0.1:3783");
        assert_eq!(apps[APP]["adapter"]["modes"], json!(["signals"]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_shell_of_t3_does_not_read_the_profile_of_the_owner() {
        let (directory, root) = claimed();
        write(&root, &FakeSystem::default(), &example()).expect("write");
        std::fs::write(directory.path().join(".zprofile"), "export SECRET=1\n").expect("write");
        let mut command =
            crate::process::clean(root.path(SHELL), &["-ilc", "echo \"$PATH:$SECRET\""]);
        command.env("HOME", directory.path());
        let text = node_release::system::complete(&mut command).expect("run");
        assert_eq!(text, format!("{}:\n", crate::layout::SYSTEM_PATH));
    }
}
