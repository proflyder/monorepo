use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::{System, remove_if_present, replace_file};

use crate::accounts::{Guard, create};
use crate::config::MacConfig;
use crate::host::Host;
use crate::layout::{
    AGENTS, CONFIG, DAEMONS, GUARD_CONFIG, GUARD_KEY, GUARD_PROGRAM, GUARD_STATE, PREFIX,
};
use crate::plan::{Entry, directories, files};
use crate::services::{LABELS, Service};
use crate::trust::Trust;

pub fn activate(root: &Root, host: &dyn Host, trust: Trust<'_>) -> anyhow::Result<String> {
    for path in [DAEMONS, AGENTS, PREFIX, GUARD_PROGRAM] {
        trust.require(path)?;
    }
    let config = MacConfig::load(&root.path(CONFIG))?;
    let guard = create(host)?;
    for entry in directories(&config, guard) {
        place_directory(root, host, &entry)?;
    }
    for entry in files(&config, guard)? {
        place_file(root, host, &entry)?;
    }
    remove_stale(root)?;
    create_guard_key(root, host, guard)
}

pub fn definitions(root: &Root) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for folder in [DAEMONS, AGENTS] {
        let path = root.path(folder);
        if !path.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(path)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.starts_with(LABELS) {
                found.push(format!("{folder}/{name}"));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn remove_stale(root: &Root) -> anyhow::Result<()> {
    let known = Service::ALL.map(Service::file);
    for path in definitions(root)? {
        if !known.contains(&path) {
            remove_if_present(&root.path(&path))
                .with_context(|| format!("cannot remove {path}"))?;
        }
    }
    Ok(())
}

pub fn place_directory(root: &Root, system: &dyn System, entry: &Entry) -> anyhow::Result<()> {
    let path = root.path(&entry.path);
    let context = || format!("cannot prepare {}", entry.path);
    match path.symlink_metadata() {
        Ok(metadata) => ensure!(metadata.is_dir(), "{} is not a folder", entry.path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&path).with_context(context)?;
        }
        Err(error) => return Err(error).with_context(context),
    }
    std::fs::set_permissions(&path, Permissions::from_mode(entry.mode)).with_context(context)?;
    system
        .own(&path, entry.holder.user, entry.holder.group)
        .with_context(context)
}

pub fn place_file(root: &Root, system: &dyn System, entry: &Entry) -> anyhow::Result<()> {
    let text = entry.text.as_deref().unwrap_or_default();
    replace_file(
        &root.path(&entry.path),
        text.as_bytes(),
        entry.mode,
        |staged| {
            system.own(staged, entry.holder.user, entry.holder.group)?;
            if entry.path == GUARD_CONFIG {
                let staged = staged.to_str().ok_or(std::io::ErrorKind::InvalidInput)?;
                system
                    .run(GUARD_PROGRAM, &["check-config", staged])
                    .map_err(std::io::Error::other)?;
            }
            Ok(())
        },
    )
    .with_context(|| format!("cannot write {}", entry.path))
}

fn create_guard_key(root: &Root, host: &dyn Host, guard: Guard) -> anyhow::Result<String> {
    if root.path(GUARD_KEY).symlink_metadata().is_ok() {
        return Ok(String::new());
    }
    host.run_as(
        guard.person(),
        GUARD_PROGRAM,
        &["init", "--state-dir", GUARD_STATE],
    )
    .context("cannot create the node key")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;
    use crate::config::tests::EXAMPLE;
    use crate::host::tests::FakeHost;
    use crate::layout::VERSIONS;
    use crate::plan::tests::GUARD;

    fn mac(host: &FakeHost) -> (tempfile::TempDir, Root) {
        host.answer("-list /Users", "_agentnode 450\nowner 501\n");
        host.answer("-list /Groups", "_agentnode 450\n");
        host.answer("-read", "RealName: Agent node guard\n");
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        for folder in [DAEMONS, AGENTS, &format!("{VERSIONS}/0.1.0/bin")] {
            std::fs::create_dir_all(root.path(folder)).expect("create");
        }
        std::os::unix::fs::symlink("versions/0.1.0", root.path("/Library/AgentNode/current"))
            .expect("link");
        std::fs::write(root.path(GUARD_PROGRAM), "guard").expect("guard");
        std::fs::write(root.path(CONFIG), EXAMPLE).expect("config");
        (directory, root)
    }

    fn run(root: &Root, host: &FakeHost) -> anyhow::Result<String> {
        let trust = Trust {
            root,
            system: host,
            administrator: rustix::process::geteuid().as_raw(),
        };
        activate(root, host, trust)
    }

    #[test]
    fn everything_in_the_plan_is_written_with_its_owner_and_mode() {
        let host = FakeHost::default();
        let (_directory, root) = mac(&host);
        run(&root, &host).expect("activate");
        let config = MacConfig::parse(EXAMPLE).expect("config");
        let mut entries = directories(&config, GUARD);
        entries.extend(files(&config, GUARD).expect("files"));
        for entry in entries {
            let path = root.path(&entry.path);
            let metadata = path.symlink_metadata().expect(&entry.path);
            assert_eq!(metadata.mode() & 0o7777, entry.mode, "{}", entry.path);
            let owned = host.owned.borrow().iter().any(|(owned, user, group)| {
                let staged = owned.with_file_name(
                    owned
                        .file_name()
                        .expect("name")
                        .to_string_lossy()
                        .trim_start_matches('.')
                        .trim_end_matches(".new"),
                );
                staged == path && (*user, *group) == (entry.holder.user, entry.holder.group)
            });
            assert!(owned, "{}", entry.path);
        }
        assert!(
            host.system
                .called("as 450 /Library/AgentNode/current/bin/hub-guard init")
        );
    }

    #[test]
    fn a_second_run_keeps_the_key_and_removes_old_services() {
        let host = FakeHost::default();
        let (_directory, root) = mac(&host);
        run(&root, &host).expect("activate");
        std::fs::write(root.path(GUARD_KEY), "key").expect("key");
        let old = root.path("/Library/LaunchDaemons/local.agent-node.old.plist");
        let other = root.path("/Library/LaunchDaemons/com.example.plist");
        for path in [&old, &other] {
            std::fs::write(path, "plist").expect("write");
        }
        host.system.calls.borrow_mut().clear();
        run(&root, &host).expect("again");
        assert!(!host.system.called(" init "));
        assert!(!old.exists() && other.exists());
        assert_eq!(std::fs::read(root.path(GUARD_KEY)).expect("key"), b"key");
    }

    #[test]
    fn a_settings_file_the_guard_refuses_does_not_replace_the_old_one() {
        let host = FakeHost::failing(&["check-config"]);
        let (_directory, root) = mac(&host);
        std::fs::create_dir(root.path("/Library/AgentNode/guard")).expect("create");
        std::fs::write(root.path(GUARD_CONFIG), "old").expect("old");
        assert!(run(&root, &host).is_err());
        assert_eq!(
            std::fs::read(root.path(GUARD_CONFIG)).expect("read"),
            b"old"
        );
    }

    #[test]
    fn a_link_in_the_place_of_a_folder_is_refused() {
        let host = FakeHost::default();
        let (_directory, root) = mac(&host);
        std::os::unix::fs::symlink("/tmp", root.path("/Library/AgentNode/owner")).expect("link");
        assert!(run(&root, &host).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_shell_of_t3_does_not_read_the_profile_of_the_owner() {
        let host = FakeHost::default();
        let (directory, root) = mac(&host);
        run(&root, &host).expect("activate");
        std::fs::write(directory.path().join(".zprofile"), "export SECRET=1\n").expect("write");
        let shell = root.path(crate::layout::SHELL);
        let mut command = crate::host::clean(
            shell.to_str().expect("text"),
            &["-ilc", "echo \"$PATH:$SECRET\""],
        );
        command.env("HOME", directory.path());
        let text = node_release::system::complete(&mut command).expect("run");
        assert_eq!(text, format!("{}:\n", crate::layout::SYSTEM_PATH));
    }
}
