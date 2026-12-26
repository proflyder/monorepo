use serde_json::json;

use crate::accounts::{Guard, NAME};
use crate::config::MacConfig;
use crate::layout::{
    ADAPTERS, APP, ATTESTATION, CONFIG, CONTROL_DIRECTORY, GUARD_CONFIG, GUARD_DIRECTORY,
    GUARD_STATE, OWNER_DIRECTORY, PREFIX, SHELL, SHELL_DIRECTORY, SOCKETS, STATE_DIRECTORY,
    VERSIONS,
};
use crate::services::Service;

const OWNER_GRANT_SECONDS: u32 = 8 * 60 * 60;
const VIEWER_GRANT_SECONDS: u32 = 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Holder {
    pub user: u32,
    pub group: u32,
}

const ROOT: Holder = Holder { user: 0, group: 0 };

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub holder: Holder,
    pub mode: u32,
    pub text: Option<String>,
}

impl Entry {
    fn directory(path: &str, holder: Holder, mode: u32) -> Self {
        Self {
            path: path.to_owned(),
            holder,
            mode,
            text: None,
        }
    }

    fn file(path: impl Into<String>, holder: Holder, mode: u32, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            holder,
            mode,
            text: Some(text.into()),
        }
    }
}

#[must_use]
pub fn directories(config: &MacConfig, guard: Guard) -> Vec<Entry> {
    let guard_only = Holder {
        user: guard.uid,
        group: guard.gid,
    };
    let shared = Holder {
        user: guard.uid,
        group: config.owner.gid,
    };
    let owner = Holder {
        user: config.owner.uid,
        group: config.owner.gid,
    };
    vec![
        Entry::directory(PREFIX, ROOT, 0o755),
        Entry::directory(VERSIONS, ROOT, 0o755),
        Entry::directory(STATE_DIRECTORY, ROOT, 0o700),
        Entry::directory(GUARD_DIRECTORY, ROOT, 0o755),
        Entry::directory(ATTESTATION, ROOT, 0o755),
        Entry::directory(SHELL_DIRECTORY, ROOT, 0o755),
        Entry::directory(SOCKETS, ROOT, 0o755),
        Entry::directory(GUARD_STATE, guard_only, 0o700),
        Entry::directory(CONTROL_DIRECTORY, guard_only, 0o700),
        Entry::directory(ADAPTERS, shared, 0o710),
        Entry::directory(OWNER_DIRECTORY, owner, 0o700),
    ]
}

pub fn files(config: &MacConfig, guard: Guard) -> anyhow::Result<Vec<Entry>> {
    let readable = Holder {
        user: 0,
        group: guard.gid,
    };
    let mut files = vec![
        Entry::file(CONFIG, ROOT, 0o644, config.text()?),
        Entry::file(GUARD_CONFIG, readable, 0o640, guard_config(config)?),
        Entry::file(SHELL, ROOT, 0o755, include_str!("../templates/zsh")),
    ];
    files.extend(
        Service::ALL
            .map(|service| Entry::file(service.file(), ROOT, 0o644, service.definition(config))),
    );
    Ok(files)
}

fn guard_config(config: &MacConfig) -> anyhow::Result<String> {
    let mut value = json!({
        "node_name": config.node,
        "relay_address": config.relay_address,
        "relay_key": config.relay_key,
        "client_relay_address": config.client_relay_address,
        "apps": {APP: {
            "connect": format!("tcp:{}", config.origin()),
            "adapter": {
                "uid": config.owner.uid,
                "gid": config.owner.gid,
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

pub fn describe(config: &MacConfig, guard: Guard, t3_policy: bool) -> anyhow::Result<String> {
    let owner = &config.owner;
    let mut lines = vec![
        format!("Node      {}", config.node),
        format!(
            "Owner     {} (user {}, group {})",
            owner.name, owner.uid, owner.gid
        ),
        format!(
            "Account   {NAME} (user {}, group {}), hidden, without a shell and a password",
            guard.uid, guard.gid
        ),
        format!("Listens   {} (T3 Code, this Mac only)", config.origin()),
        format!("Connects  {} (relay)", config.relay_address),
        format!(
            "Phones    {} (relay address in the QR code)",
            config.client_relay_address
        ),
        "Fetches   android.googleapis.com twice a day (revoked attestation keys)".to_owned(),
        "Space     about 0.5 GB for each of two versions".to_owned(),
        String::new(),
        "Agents".to_owned(),
    ];
    for (agent, program) in &config.agents {
        lines.push(format!("  {:<8}{}", agent.name(), program.display()));
    }
    lines.push(String::new());
    lines.push("Services".to_owned());
    for service in Service::ALL {
        let account = match service {
            Service::Guard => NAME,
            Service::Revocations => "root",
            Service::Pairing | Service::T3 | Service::Adapter => &owner.name,
        };
        lines.push(format!(
            "  {:<40}{:<8}as {account}",
            service.label(),
            service.domain(owner)
        ));
    }
    lines.push(String::new());
    lines.push("Folders and files".to_owned());
    let named = |id: u32| match id {
        0 => "root".to_owned(),
        id if id == guard.uid => NAME.to_owned(),
        id if id == owner.uid => owner.name.clone(),
        other => other.to_string(),
    };
    for entry in directories(config, guard)
        .iter()
        .chain(&files(config, guard)?)
    {
        let slash = if entry.text.is_none() { "/" } else { "" };
        lines.push(format!(
            "  {:04o} {:<14}{:<6}{}{slash}",
            entry.mode,
            named(entry.holder.user),
            entry.holder.group,
            entry.path
        ));
    }
    lines.push(String::new());
    lines.push(
        "Not touched: the home folder, Homebrew, logins of the agents, power settings, firewall"
            .to_owned(),
    );
    if t3_policy {
        lines.push(
            "Attention: this Mac has a T3 Code policy for the whole machine; it also limits the hub"
                .to_owned(),
        );
    }
    Ok(lines.join("\n") + "\n")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::tests::example;

    pub const GUARD: Guard = Guard { uid: 450, gid: 450 };

    fn entries() -> Vec<Entry> {
        let config = example();
        let mut entries = directories(&config, GUARD);
        entries.extend(files(&config, GUARD).expect("files"));
        entries
    }

    fn entry(path: &str) -> Entry {
        entries()
            .into_iter()
            .find(|entry| entry.path == path)
            .expect(path)
    }

    #[test]
    fn everything_root_runs_or_reads_belongs_to_root() {
        for entry in entries() {
            assert_eq!(entry.mode & 0o022, 0, "{}", entry.path);
            if entry.text.is_some() {
                assert_eq!(entry.holder.user, 0, "{}", entry.path);
            }
        }
        for path in [PREFIX, VERSIONS, GUARD_DIRECTORY, SHELL_DIRECTORY, SOCKETS] {
            assert_eq!(entry(path).holder, ROOT, "{path}");
        }
    }

    #[test]
    fn the_owner_cannot_read_what_belongs_to_the_guard() {
        for path in [GUARD_STATE, CONTROL_DIRECTORY] {
            let entry = entry(path);
            assert_eq!((entry.holder.user, entry.mode), (GUARD.uid, 0o700));
        }
        let config = entry(GUARD_CONFIG);
        assert_eq!((config.holder.group, config.mode), (GUARD.gid, 0o640));
        let adapters = entry(ADAPTERS);
        assert_eq!((adapters.holder.user, adapters.mode), (GUARD.uid, 0o710));
    }

    #[test]
    fn nothing_is_written_outside_of_the_own_folders() {
        for entry in entries() {
            assert!(
                entry.path.starts_with(PREFIX)
                    || entry
                        .path
                        .starts_with("/Library/LaunchDaemons/local.agent-node.")
                    || entry
                        .path
                        .starts_with("/Library/LaunchAgents/local.agent-node."),
                "{}",
                entry.path
            );
        }
    }

    #[test]
    fn the_plan_names_every_path_account_service_and_address() {
        let config = example();
        let text = describe(&config, GUARD, true).expect("plan");
        for entry in entries() {
            assert!(text.contains(&entry.path), "{}", entry.path);
        }
        for service in Service::ALL {
            assert!(text.contains(&service.label()));
        }
        for part in [
            "_agentnode",
            "127.0.0.1:3783",
            "192.0.2.10:7443",
            "Attention",
        ] {
            assert!(text.contains(part), "{part}");
        }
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
}
