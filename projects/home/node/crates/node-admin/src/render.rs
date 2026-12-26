use node_egress::address::special_v4_networks;
use serde_json::{Map, Value, json};

use crate::config::NodeConfig;
use crate::instance::Instance;
use crate::layout::{FIREWALL, GUARD_CONFIG, GUARD_GROUP, SYSUSERS, TMPFILES, UNITS};
use node_release::agent::Agent;

const HARDENING: &str = include_str!("../templates/hardening.conf");
const GUARD_SERVICE: &str = include_str!("../templates/node-guard.service");
const FIREWALL_SERVICE: &str = include_str!("../templates/node-firewall.service");
const FIREWALL_RULES: &str = include_str!("../templates/firewall.nft");
const GITCRED_SOCKET: &str = include_str!("../templates/node-gitcred.socket");
const GITCRED_SERVICE: &str = include_str!("../templates/node-gitcred.service");
const INSTANCE_UNITS: &[(&str, &str)] = &[
    (
        "node-{{instance}}.target",
        include_str!("../templates/node-instance.target"),
    ),
    (
        "node-netns-{{instance}}.service",
        include_str!("../templates/node-netns-instance.service"),
    ),
    (
        "node-egress-{{instance}}.socket",
        include_str!("../templates/node-egress-instance.socket"),
    ),
    (
        "node-egress-{{instance}}.service",
        include_str!("../templates/node-egress-instance.service"),
    ),
    (
        "node-t3-{{instance}}.service",
        include_str!("../templates/node-t3-instance.service"),
    ),
    (
        "node-door-{{instance}}.socket",
        include_str!("../templates/node-door-instance.socket"),
    ),
    (
        "node-door-{{instance}}.service",
        include_str!("../templates/node-door-instance.service"),
    ),
    (
        "node-pairing-{{instance}}.socket",
        include_str!("../templates/node-pairing-instance.socket"),
    ),
    (
        "node-pairing-{{instance}}@.service",
        include_str!("../templates/node-pairing-instance@.service"),
    ),
    (
        "node-adapter-{{instance}}.service",
        include_str!("../templates/node-adapter-instance.service"),
    ),
];
const PLAIN: &[(&str, &str)] = &[
    (
        "/etc/node/gitconfig",
        include_str!("../templates/gitconfig"),
    ),
    (
        "/etc/sysctl.d/90-node.conf",
        include_str!("../templates/sysctl.conf"),
    ),
    (
        "/etc/systemd/journald.conf.d/node.conf",
        include_str!("../templates/journald.conf"),
    ),
    (
        "/etc/systemd/journald@node-apps.conf",
        include_str!("../templates/journald-apps.conf"),
    ),
];

pub const FIXED_PATHS: &[&str] = &[
    SYSUSERS,
    TMPFILES,
    CLAUDE_SETTINGS,
    T3_POLICY,
    CODEX_SETTINGS,
    "/etc/sysctl.d/90-node.conf",
    "/etc/systemd/journald.conf.d/node.conf",
    "/etc/systemd/journald@node-apps.conf",
];
const CODEX_SETTINGS: &str = "/etc/codex/config.toml";
pub const CLAUDE_SETTINGS: &str = "/etc/claude-code/managed-settings.json";
const T3_POLICY: &str = "/etc/t3code/policy.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Public,
    Root,
    Group(&'static str),
}

impl Access {
    #[must_use]
    pub const fn mode(self) -> u32 {
        match self {
            Self::Public => 0o644,
            Self::Root => 0o600,
            Self::Group(_) => 0o640,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Mask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub path: String,
    pub access: Access,
    pub content: Content,
}

impl Rendered {
    fn text(path: impl Into<String>, access: Access, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            access,
            content: Content::Text(content.into()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Account {
    pub uid: u32,
    pub gid: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Accounts {
    pub guard: u32,
    pub owner: Account,
    pub assistant: Account,
}

impl Accounts {
    const fn of(self, instance: Instance) -> Account {
        match instance {
            Instance::Owner => self.owner,
            Instance::Assistant => self.assistant,
        }
    }
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (key, value)| {
            text.replace(&format!("{{{{{key}}}}}"), value)
        })
}

#[must_use]
pub fn accounts() -> [Rendered; 2] {
    [
        Rendered::text(
            SYSUSERS,
            Access::Public,
            include_str!("../templates/sysusers.conf"),
        ),
        Rendered::text(
            TMPFILES,
            Access::Public,
            include_str!("../templates/tmpfiles.conf"),
        ),
    ]
}

#[must_use]
pub fn files(config: &NodeConfig, users: Accounts, enabled: &[Instance]) -> Vec<Rendered> {
    let mut files = vec![Rendered::text(
        GUARD_CONFIG,
        Access::Group(GUARD_GROUP),
        pretty(&guard_config(config, users, enabled)),
    )];
    files.extend(
        PLAIN
            .iter()
            .map(|&(path, text)| Rendered::text(path, Access::Public, text)),
    );
    files.extend(shared_units(config));
    files.push(Rendered::text(FIREWALL, Access::Root, firewall(config)));
    files.extend(config.agents.iter().map(|&agent| agent_settings(agent)));
    files.push(Rendered::text(
        T3_POLICY,
        Access::Public,
        pretty(&t3_policy(
            &config.node,
            Instance::Assistant,
            &host_agents(config),
        )),
    ));
    if let Some(app) = &config.github_app {
        let accounts: Vec<_> = Instance::ALL
            .into_iter()
            .map(|instance| {
                json!({
                    "name": instance.name(),
                    "uid": users.of(instance).uid,
                    "repositories": config.repositories(instance),
                })
            })
            .collect();
        let settings = json!({
            "app_id": app.app_id,
            "installation_id": app.installation_id,
            "accounts": accounts,
        });
        files.push(Rendered::text(
            "/etc/node/gitcred.json",
            Access::Group("node-gitcred"),
            pretty(&settings),
        ));
    }
    for instance in Instance::ALL {
        files.extend(instance_files(config, instance, users));
    }
    files
}

fn shared_units(config: &NodeConfig) -> Vec<Rendered> {
    let mut units = vec![
        ("node-firewall.service", FIREWALL_SERVICE),
        ("node-guard.service", GUARD_SERVICE),
    ];
    if config.github_app.is_some() {
        units.push(("node-gitcred.socket", GITCRED_SOCKET));
        units.push(("node-gitcred.service", GITCRED_SERVICE));
    }
    units
        .into_iter()
        .map(|(name, template)| {
            Rendered::text(
                format!("{UNITS}/{name}"),
                Access::Public,
                fill(template, &[("service_hardening", HARDENING.trim_end())]),
            )
        })
        .collect()
}

fn instance_files(config: &NodeConfig, instance: Instance, users: Accounts) -> Vec<Rendered> {
    let guard_uid = users.guard.to_string();
    let values = [
        ("instance", instance.name()),
        ("user", instance.user()),
        ("memory", instance.memory()),
        ("tasks", instance.tasks()),
        ("app_hardening", instance.hardening()),
        ("service_hardening", HARDENING.trim_end()),
        ("adapter_mode", instance.adapter_mode()),
        ("adapter_targets", instance.adapter_targets()),
        ("guard_uid", &guard_uid),
        ("pairing_scopes", instance.pairing_scopes()),
    ];
    let mut files: Vec<_> = INSTANCE_UNITS
        .iter()
        .map(|(name, template)| {
            Rendered::text(
                format!("{UNITS}/{}", fill(name, &values)),
                Access::Public,
                fill(template, &values),
            )
        })
        .collect();
    let mut hosts = config.hosts(instance).to_vec();
    hosts.extend(config.private_probe_host.clone());
    files.push(Rendered::text(
        format!("/etc/node/egress/{instance}.json"),
        Access::Group("node-egress"),
        pretty(&json!({"hosts": hosts})),
    ));
    if instance == Instance::Assistant {
        files.push(Rendered::text(
            "/etc/node/adapter/assistant.json",
            Access::Group(instance.user()),
            pretty(&json!({"targets": config.assistant.targets})),
        ));
    }
    let agents = config.agents_of(instance);
    if !agents.is_empty() {
        files.push(Rendered::text(
            format!("/etc/node/t3/{instance}.json"),
            Access::Public,
            pretty(&t3_policy(&config.node, instance, &agents)),
        ));
    }
    files.push(Rendered {
        path: format!("{UNITS}/user@{}.service", users.of(instance).uid),
        access: Access::Public,
        content: Content::Mask,
    });
    files
}

fn firewall(config: &NodeConfig) -> String {
    let resolvers: Vec<_> = config.resolvers.iter().map(ToString::to_string).collect();
    let special: Vec<_> = special_v4_networks().collect();
    fill(
        FIREWALL_RULES,
        &[
            ("resolvers", &resolvers.join(", ")),
            ("special", &special.join(", ")),
            ("relay_address", &config.relay_address.ip().to_string()),
            ("relay_port", &config.relay_address.port().to_string()),
        ],
    )
}

fn guard_config(config: &NodeConfig, users: Accounts, enabled: &[Instance]) -> Value {
    let apps: Map<String, Value> = enabled
        .iter()
        .map(|&instance| {
            let Account { uid, gid } = users.of(instance);
            let limits: Map<String, Value> = instance
                .max_durations()
                .iter()
                .map(|&(role, seconds)| (role.to_owned(), seconds.into()))
                .collect();
            let mut app = json!({
                "adapter": {"uid": uid, "gid": gid, "modes": [instance.adapter_mode()]},
                "max_duration_s": limits,
            });
            if instance == Instance::Owner {
                app["connect"] = format!("unix:{}", instance.door()).into();
            }
            (format!("t3-{instance}"), app)
        })
        .collect();
    let mut guard = json!({
        "node_name": config.node,
        "relay_address": config.relay_address.to_string(),
        "relay_key": config.relay_key,
        "client_relay_address": config.client_relay_address,
        "apps": apps,
    });
    if let Some(app) = &config.android_app {
        guard["android_app"] = json!(app);
    }
    guard
}

fn agent_settings(agent: Agent) -> Rendered {
    match agent {
        Agent::Claude => {
            Rendered::text(CLAUDE_SETTINGS, Access::Public, pretty(&claude_settings()))
        }
        Agent::Codex => Rendered::text(
            CODEX_SETTINGS,
            Access::Public,
            include_str!("../templates/codex.toml"),
        ),
    }
}

fn host_agents(config: &NodeConfig) -> Vec<Agent> {
    let agents = config.agents_of(Instance::Assistant);
    if agents.is_empty() {
        return config.agents.clone();
    }
    agents
}

fn claude_settings() -> Value {
    json!({
        "permissions": {"disableBypassPermissionsMode": "disable"},
        "disableClaudeAiConnectors": true,
        "disableRemoteControl": true,
        "env": {
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            "DISABLE_AUTOUPDATER": "1",
            "DISABLE_ERROR_REPORTING": "1",
            "DISABLE_TELEMETRY": "1",
        },
    })
}

fn t3_policy(node: &str, instance: Instance, agents: &[Agent]) -> Value {
    let locked = |value: Value| json!({"value": value, "locked": true});
    let drivers: Vec<_> = agents.iter().map(|agent| agent.driver()).collect();
    let instances: Map<String, Value> = agents
        .iter()
        .map(|agent| {
            let path = format!("/opt/node/current/{}", agent.program());
            (
                agent.driver().to_owned(),
                json!({"locked": true, "binaryPath": path}),
            )
        })
        .collect();
    json!({
        "schemaVersion": 1,
        "organization": node,
        "settings": {
            "defaultRuntimeMode": {"value": "approval-required", "locked": false},
            "enableProviderUpdateChecks": locked(false.into()),
            "autoUpdateProviders": locked(false.into()),
            "storageCleanup.logsAfterDays": locked(14.into()),
        },
        "limits": {
            "maxRuntimeMode": instance.runtime_mode(),
            "clients": ["local-browser", "remote"],
            "connect": false,
            "telemetry": false,
            "webhookTasks": false,
            "previewTunnel": false,
            "browserCookieImport": false,
            "linkedEnvironments": false,
            "worktreeLayoutCommands": instance == Instance::Owner,
            "providers": {"allowedDrivers": drivers, "instances": instances},
            "updates": {"mode": "off", "allowNightly": false},
        },
    })
}

fn pretty(value: &Value) -> String {
    format!("{value:#}\n")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::config::tests::example;

    const USERS: Accounts = Accounts {
        guard: 980,
        owner: Account { uid: 991, gid: 891 },
        assistant: Account { uid: 992, gid: 892 },
    };

    pub fn rendered() -> Vec<Rendered> {
        files(&example(), USERS, &Instance::ALL)
    }

    pub fn text(path: &str) -> String {
        let file = rendered()
            .into_iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path} is not rendered"));
        match file.content {
            Content::Text(text) => text,
            Content::Mask => panic!("{path} is a mask"),
        }
    }

    fn unit(name: &str) -> String {
        text(&format!("{UNITS}/{name}"))
    }

    fn values<'a>(unit: &'a str, key: &str) -> Vec<&'a str> {
        unit.lines()
            .filter_map(|line| line.split_once('='))
            .filter(|&(name, _)| name == key)
            .map(|(_, value)| value)
            .collect()
    }

    fn services() -> Vec<(String, String)> {
        rendered()
            .into_iter()
            .filter(|file| file.path.starts_with(UNITS) && file.path.ends_with(".service"))
            .filter_map(|file| match file.content {
                Content::Text(text) => Some((file.path, text)),
                Content::Mask => None,
            })
            .collect()
    }

    #[test]
    fn no_placeholder_is_left_and_no_path_is_written_twice() {
        let mut paths = BTreeSet::new();
        for file in rendered().into_iter().chain(accounts()) {
            assert!(paths.insert(file.path.clone()), "{} twice", file.path);
            if let Content::Text(text) = file.content {
                assert!(!text.contains("{{"), "{}", file.path);
                assert!(!text.contains("}}"), "{}", file.path);
            }
        }
    }

    #[test]
    fn every_unit_line_is_a_section_or_an_assignment() {
        for (path, text) in services() {
            let mut section = "";
            for line in text.lines().filter(|line| !line.is_empty()) {
                if let Some(name) = line.strip_prefix('[') {
                    section = name.strip_suffix(']').expect("section");
                    assert!(["Unit", "Service", "Install"].contains(&section), "{path}");
                } else {
                    assert!(!section.is_empty() && line.contains('='), "{path}: {line}");
                }
            }
        }
    }

    #[test]
    fn units_named_by_other_units_exist() {
        let names: BTreeSet<_> = rendered()
            .into_iter()
            .filter_map(|file| {
                file.path
                    .strip_prefix("/etc/systemd/system/")
                    .map(str::to_owned)
            })
            .collect();
        for file in rendered() {
            let Content::Text(text) = file.content else {
                continue;
            };
            for key in ["Requires", "Wants", "BindsTo", "After", "PartOf"] {
                for name in values(&text, key).join(" ").split_whitespace() {
                    assert!(
                        !name.starts_with("node-") || names.contains(name),
                        "{}: {key}={name}",
                        file.path
                    );
                }
            }
        }
    }

    #[test]
    fn every_long_running_service_is_confined() {
        for (path, text) in services() {
            let oneshot = values(&text, "Type") == ["oneshot"];
            if oneshot && !path.contains("pairing") {
                continue;
            }
            let user = values(&text, "User");
            assert!(user.len() == 1 && user[0].starts_with("node-"), "{path}");
            assert_eq!(values(&text, "NoNewPrivileges"), ["yes"], "{path}");
            assert_eq!(values(&text, "CapabilityBoundingSet"), [""], "{path}");
            assert_eq!(values(&text, "ProtectSystem"), ["strict"], "{path}");
            assert_eq!(values(&text, "ProtectHome"), ["yes"], "{path}");
            assert_eq!(values(&text, "PrivateTmp"), ["yes"], "{path}");
            let makes_sandboxes = path.ends_with("/node-t3-owner.service");
            let sealed: &[&str] = if makes_sandboxes { &[] } else { &["yes"] };
            assert_eq!(values(&text, "RestrictSUIDSGID"), sealed, "{path}");
            if !oneshot {
                assert_eq!(values(&text, "MemoryMax").len(), 1, "{path}");
                assert_eq!(values(&text, "TasksMax").len(), 1, "{path}");
            }
        }
    }

    #[test]
    fn everything_near_an_app_lives_in_its_namespace() {
        for instance in Instance::ALL {
            let expected = format!("/run/netns/node-{instance}");
            for name in [
                format!("node-t3-{instance}.service"),
                format!("node-pairing-{instance}@.service"),
                format!("node-door-{instance}.service"),
                format!("node-adapter-{instance}.service"),
                format!("node-egress-{instance}.socket"),
            ] {
                assert_eq!(
                    values(&unit(&name), "NetworkNamespacePath"),
                    [expected.as_str()],
                    "{name}"
                );
            }
            let egress = unit(&format!("node-egress-{instance}.service"));
            assert!(values(&egress, "NetworkNamespacePath").is_empty());
        }
    }

    #[test]
    fn the_namespace_has_no_interface_but_loopback() {
        for instance in Instance::ALL {
            let unit = unit(&format!("node-netns-{instance}.service"));
            for word in ["veth", "route", "addr", "bridge"] {
                assert!(!unit.contains(word), "{word}");
            }
        }
    }

    #[test]
    fn an_app_sees_only_its_own_data() {
        for (instance, other) in [
            (Instance::Owner, Instance::Assistant),
            (Instance::Assistant, Instance::Owner),
        ] {
            let unit = unit(&instance.t3_service());
            assert_eq!(values(&unit, "User"), [instance.user()]);
            assert_eq!(values(&unit, "BindPaths"), [instance.directory()]);
            assert_eq!(values(&unit, "TemporaryFileSystem"), ["/srv:ro"]);
            assert!(!unit.contains(other.name()));
            let hidden = values(&unit, "InaccessiblePaths").join(" ");
            for path in [
                "/etc/node/credentials",
                "/etc/node/guard",
                "/var/lib/node-guard",
                "/var/lib/node ",
                "/run/node/apps",
                "/run/hub-guard",
                "-/run/node-guard",
                "-/run/dbus",
                "-/run/systemd/private",
            ] {
                assert!(hidden.contains(path), "{path}");
            }
        }
    }

    #[test]
    fn only_the_assistant_loses_user_namespaces_and_codex() {
        let owner = unit("node-t3-owner.service");
        let assistant = unit("node-t3-assistant.service");
        assert!(values(&owner, "RestrictNamespaces").is_empty());
        assert_eq!(values(&assistant, "RestrictNamespaces"), ["yes"]);
        let drivers = |instance: &str| {
            let policy: Value =
                serde_json::from_str(&text(&format!("/etc/node/t3/{instance}.json")))
                    .expect("policy");
            policy["limits"]["providers"]["allowedDrivers"].clone()
        };
        assert_eq!(drivers("owner"), json!(["claudeAgent", "codex"]));
        assert_eq!(drivers("assistant"), json!(["claudeAgent"]));
    }

    #[test]
    fn only_chosen_agents_get_a_driver_and_settings() {
        for (agent, driver, own, foreign) in [
            (
                Agent::Claude,
                "claudeAgent",
                CLAUDE_SETTINGS,
                CODEX_SETTINGS,
            ),
            (Agent::Codex, "codex", CODEX_SETTINGS, CLAUDE_SETTINGS),
        ] {
            let mut config = example();
            config.agents = vec![agent];
            let rendered = files(&config, USERS, &[Instance::Owner]);
            let has = |path: &str| rendered.iter().any(|file| file.path == path);
            assert!(has(own) && !has(foreign), "{agent}");
            assert_eq!(
                has("/etc/node/t3/assistant.json"),
                agent == Agent::Claude,
                "{agent}"
            );
            for file in &rendered {
                let Content::Text(text) = &file.content else {
                    continue;
                };
                if file.path == T3_POLICY || file.path.starts_with("/etc/node/t3/") {
                    let policy: Value = serde_json::from_str(text).expect("policy");
                    let providers = &policy["limits"]["providers"];
                    assert_eq!(providers["allowedDrivers"], json!([driver]));
                    let pinned = providers["instances"].as_object().expect("instances");
                    assert_eq!(pinned.keys().collect::<Vec<_>>(), [driver]);
                }
                if file.path == T3_POLICY {
                    assert!(text.contains("\"maxRuntimeMode\": \"auto-accept-edits\""));
                }
            }
        }
    }

    #[test]
    fn a_policy_closes_every_cloud_feature() {
        for path in [
            "/etc/node/t3/owner.json",
            "/etc/node/t3/assistant.json",
            "/etc/t3code/policy.json",
        ] {
            let policy: Value = serde_json::from_str(&text(path)).expect("policy");
            let limits = &policy["limits"];
            for key in [
                "connect",
                "telemetry",
                "webhookTasks",
                "previewTunnel",
                "browserCookieImport",
                "linkedEnvironments",
            ] {
                assert_eq!(limits[key], false, "{path} {key}");
            }
            assert_eq!(limits["updates"]["mode"], "off");
            assert_ne!(limits["maxRuntimeMode"], "full-access");
            assert!(
                limits["clients"]
                    .as_array()
                    .expect("clients")
                    .contains(&json!("remote"))
            );
        }
    }

    #[test]
    fn an_adapter_runs_as_its_app_without_the_data_of_the_app() {
        for (instance, mode) in [(Instance::Owner, "signals"), (Instance::Assistant, "tasks")] {
            let unit = unit(&format!("node-adapter-{instance}.service"));
            assert_eq!(values(&unit, "User"), [instance.user()]);
            assert!(values(&unit, "ExecStart")[0].contains(&format!("t3-adapter {mode}")));
            assert!(values(&unit, "InaccessiblePaths")[0].contains("/srv/node "));
            let state = format!("/var/lib/node-adapter/{instance}");
            assert_eq!(values(&unit, "ReadWritePaths"), [state]);
        }
    }

    #[test]
    fn the_guard_knows_only_enabled_apps() {
        for (enabled, golden) in [
            (
                &[Instance::Owner][..],
                include_str!("../testdata/guard-owner.json"),
            ),
            (&Instance::ALL, include_str!("../testdata/guard-both.json")),
        ] {
            let rendered = files(&example(), USERS, enabled);
            let guard = &rendered[0];
            assert_eq!(guard.path, "/etc/node/guard/guard.json");
            assert_eq!(guard.access, Access::Group("node-guard"));
            assert_eq!(guard.access.mode(), 0o640);
            let Content::Text(text) = &guard.content else {
                panic!("no text");
            };
            let written: Value = serde_json::from_str(text).expect("guard");
            let expected: Value = serde_json::from_str(golden).expect("golden");
            assert_eq!(written, expected);
        }
    }

    #[test]
    fn an_adapter_gets_its_settings_from_the_unit() {
        let settings = |instance: Instance| {
            let unit = unit(&format!("node-adapter-{instance}.service"));
            values(&unit, "Environment")
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            settings(Instance::Owner),
            [
                "T3_ORIGIN=http://127.0.0.1:3773",
                "PAIRING_SOCKET=/run/node/pairing/owner.sock",
                "GUARD_SOCKET=/run/hub-guard/adapters/t3-owner.signals.sock",
                "GUARD_UID=980",
                "STATE_DIR=/var/lib/node-adapter/owner",
            ]
        );
        assert_eq!(
            settings(Instance::Assistant),
            [
                "T3_ORIGIN=http://127.0.0.1:3773",
                "PAIRING_SOCKET=/run/node/pairing/assistant.sock",
                "GUARD_SOCKET=/run/hub-guard/adapters/t3-assistant.tasks.sock",
                "GUARD_UID=980",
                "STATE_DIR=/var/lib/node-adapter/assistant",
                "TARGETS_FILE=/etc/node/adapter/assistant.json",
            ]
        );
    }

    #[test]
    fn only_the_assistant_has_a_list_of_targets() {
        let mut config = example();
        let target = json!({"project": "p-1", "provider": "claude", "model": "m", "mode": "auto-accept-edits"});
        config
            .assistant
            .targets
            .insert("home".to_owned(), target.clone());
        let lists: Vec<_> = files(&config, USERS, &Instance::ALL)
            .into_iter()
            .filter(|file| file.path.starts_with("/etc/node/adapter/"))
            .collect();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].path, "/etc/node/adapter/assistant.json");
        assert_eq!(lists[0].access, Access::Group("node-assistant"));
        let Content::Text(text) = &lists[0].content else {
            panic!("no text");
        };
        let written: Value = serde_json::from_str(text).expect("list");
        assert_eq!(written, json!({"targets": {"home": target}}));
    }

    #[test]
    fn a_pairing_code_goes_only_to_the_adapter_that_asks() {
        for (instance, scopes) in [
            (Instance::Owner, "--scope orchestration:read"),
            (
                Instance::Assistant,
                "--scope orchestration:read --scope orchestration:operate",
            ),
        ] {
            let socket = unit(&format!("node-pairing-{instance}.socket"));
            let path = format!("/run/node/pairing/{instance}.sock");
            assert_eq!(values(&socket, "ListenStream"), [path]);
            assert_eq!(values(&socket, "Accept"), ["yes"]);
            assert_eq!(values(&socket, "SocketUser"), ["root"]);
            assert_eq!(values(&socket, "SocketGroup"), [instance.user()]);
            assert_eq!(values(&socket, "SocketMode"), ["0660"]);
            assert_eq!(values(&socket, "MaxConnections"), ["2"]);
            assert_eq!(values(&socket, "TriggerLimitBurst"), ["12"]);

            let service = unit(&format!("node-pairing-{instance}@.service"));
            assert_eq!(values(&service, "User"), [instance.user()]);
            assert_eq!(values(&service, "StandardOutput"), ["socket"]);
            assert_eq!(values(&service, "StandardError"), ["journal"]);
            let command = values(&service, "ExecStart")[0];
            assert!(command.contains(" --ttl 2m "));
            assert!(
                command.ends_with(&format!("node-adapter {scopes}")),
                "{command}"
            );

            let app = unit(&instance.t3_service());
            assert!(
                values(&app, "InaccessiblePaths")
                    .join(" ")
                    .contains("/run/node/pairing")
            );
        }
    }

    #[test]
    fn the_guard_may_give_adapter_sockets_to_the_app_groups() {
        let unit = unit("node-guard.service");
        assert_eq!(
            values(&unit, "SupplementaryGroups"),
            ["node-agent node-assistant"]
        );
        assert_eq!(values(&unit, "SystemCallFilter").last(), Some(&"@chown"));
        let [_, directories] = accounts();
        let Content::Text(text) = directories.content else {
            panic!("no text");
        };
        assert!(text.contains("d /run/hub-guard/adapters 0771 root node-guard -"));
    }

    #[test]
    fn doors_open_only_for_the_guard() {
        for instance in Instance::ALL {
            let unit = unit(&format!("node-door-{instance}.socket"));
            assert_eq!(values(&unit, "ListenStream"), [instance.door()]);
            assert_eq!(values(&unit, "SocketUser"), ["root"]);
            assert_eq!(values(&unit, "SocketGroup"), ["node-guard"]);
            assert_eq!(values(&unit, "SocketMode"), ["0660"]);
        }
    }

    #[test]
    fn the_assistant_does_not_start_by_default() {
        let instances: Vec<_> = INSTANCE_UNITS
            .iter()
            .filter(|(_, text)| text.contains("[Install]"))
            .map(|&(name, _)| name)
            .collect();
        assert_eq!(instances, ["node-{{instance}}.target"]);
        assert_eq!(crate::state::State::default().enabled(), [Instance::Owner]);
    }

    #[test]
    fn user_managers_of_the_apps_are_masked() {
        for uid in [991, 992] {
            let path = format!("{UNITS}/user@{uid}.service");
            assert!(
                rendered()
                    .iter()
                    .any(|file| file.path == path && file.content == Content::Mask)
            );
        }
    }

    #[test]
    fn private_settings_are_not_public() {
        for file in rendered() {
            let private = ["guard.json", "gitcred.json", "firewall.nft"]
                .iter()
                .any(|name| file.path.ends_with(name))
                || file.path.contains("/egress/")
                || file.path.contains("/adapter/");
            assert_eq!(private, file.access != Access::Public, "{}", file.path);
        }
    }

    #[test]
    fn the_token_service_exists_only_with_an_app() {
        let mut config = example();
        config.github_app = None;
        assert!(
            files(&config, USERS, &Instance::ALL)
                .iter()
                .all(|file| !file.path.contains("gitcred"))
        );
    }

    fn chain<'a>(rules: &'a str, name: &str) -> Vec<&'a str> {
        rules
            .split(&format!("chain {name} {{"))
            .nth(1)
            .expect("chain")
            .lines()
            .map(str::trim)
            .take_while(|line| *line != "}")
            .filter(|line| !line.is_empty())
            .collect()
    }

    #[test]
    fn the_firewall_drops_by_default() {
        let rules = text(FIREWALL);
        for name in ["input", "forward", "output"] {
            let first = chain(&rules, name)[0];
            assert!(first.ends_with("policy drop;"), "{name}: {first}");
        }
        assert_eq!(
            chain(&rules, "input")[1..],
            ["iif \"lo\" accept", "ct state established,related accept"]
        );
        assert_eq!(chain(&rules, "forward").len(), 1);
        assert_eq!(rules.matches('{').count(), rules.matches('}').count());
    }

    #[test]
    fn private_networks_are_closed_before_any_public_port_opens() {
        let rules = text(FIREWALL);
        let output = chain(&rules, "output");
        let position = |part: &str| {
            output
                .iter()
                .position(|line| line.contains(part))
                .unwrap_or_else(|| panic!("{part}"))
        };
        let closed = position("ip daddr @special reject");
        for (index, line) in output.iter().enumerate() {
            let narrow = line.contains("oif \"lo\"")
                || line.contains("ct state")
                || line.contains("@resolvers")
                || line.contains("ip daddr 192.0.2.10 tcp dport 7443");
            if line.ends_with("accept") && !narrow {
                assert!(index > closed, "{line}");
                assert!(line.contains("skuid"), "{line}");
            }
        }
        assert_eq!(output.last(), Some(&"reject"));
        assert!(rules.contains("10.0.0.0/8, "));
        assert!(rules.contains("192.168.0.0/16, "));
    }

    #[test]
    fn app_users_have_no_rule_in_the_firewall() {
        let rules = text(FIREWALL);
        for account in ["node-agent", "node-assistant", "node-door"] {
            assert!(!rules.contains(account), "{account}");
        }
    }

    #[test]
    fn every_account_is_declared() {
        let [accounts, _] = accounts();
        let Content::Text(text) = accounts.content else {
            panic!("no text");
        };
        let declared: Vec<_> = text
            .lines()
            .filter_map(|line| line.split_whitespace().nth(1))
            .collect();
        assert_eq!(declared, crate::layout::ACCOUNTS);
    }
}
