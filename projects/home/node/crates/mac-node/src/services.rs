use std::time::Duration;

use anyhow::{Context, bail};
use clap::ValueEnum;
use node_release::system::System;
use serde_json::{Value, json};

use crate::accounts::NAME;
use crate::config::{MacConfig, Owner};
use crate::layout::{AGENTS, CURRENT_ADMIN, DAEMONS, PAIRING_SOCKET};
use crate::plist::plist;

pub const LABELS: &str = "local.agent-node.";
const LAUNCHCTL: &str = "/bin/launchctl";
const PRIVATE: u32 = 0o077;
const SOCKET_MODE: u32 = 0o600;
const RESTART_AFTER_SECONDS: u32 = 10;
const FETCH_HOURS: [u32; 2] = [4, 16];
const STOP_ATTEMPTS: u32 = 100;
const STOP_PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Service {
    Guard,
    Pairing,
    Revocations,
    T3,
    Adapter,
}

impl Service {
    pub const ALL: [Self; 5] = [
        Self::Guard,
        Self::Pairing,
        Self::Revocations,
        Self::T3,
        Self::Adapter,
    ];
    pub const RUNNING: [Self; 3] = [Self::Guard, Self::T3, Self::Adapter];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Guard => "guard",
            Self::Pairing => "pairing",
            Self::Revocations => "revocations",
            Self::T3 => "t3",
            Self::Adapter => "adapter",
        }
    }

    #[must_use]
    pub fn label(self) -> String {
        format!("{LABELS}{}", self.name())
    }

    #[must_use]
    pub const fn in_session(self) -> bool {
        matches!(self, Self::T3 | Self::Adapter)
    }

    #[must_use]
    pub fn file(self) -> String {
        let folder = if self.in_session() { AGENTS } else { DAEMONS };
        format!("{folder}/{}.plist", self.label())
    }

    #[must_use]
    pub fn domain(self, owner: &Owner) -> String {
        if self.in_session() {
            format!("gui/{}", owner.uid)
        } else {
            "system".to_owned()
        }
    }

    #[must_use]
    pub fn target(self, owner: &Owner) -> String {
        format!("{}/{}", self.domain(owner), self.label())
    }

    #[must_use]
    pub fn definition(self, config: &MacConfig) -> String {
        let mut value = json!({
            "Label": self.label(),
            "ProgramArguments": [CURRENT_ADMIN, "service", self.name()],
            "Umask": PRIVATE,
            "WorkingDirectory": "/",
            "HardResourceLimits": {"Core": 0},
        });
        let special = match self {
            Self::Guard => json!({
                "UserName": NAME,
                "GroupName": NAME,
                "KeepAlive": true,
                "ThrottleInterval": RESTART_AFTER_SECONDS,
            }),
            Self::Pairing => json!({
                "UserName": config.owner.name,
                "inetdCompatibility": {"Wait": false, "Instances": 2},
                "Sockets": {"Listener": {
                    "SockPathName": PAIRING_SOCKET,
                    "SockPathOwner": config.owner.uid,
                    "SockPathGroup": config.owner.gid,
                    "SockPathMode": SOCKET_MODE,
                }},
            }),
            Self::Revocations => json!({
                "RunAtLoad": true,
                "StartCalendarInterval": FETCH_HOURS.map(|hour| json!({"Hour": hour, "Minute": 10})),
            }),
            Self::T3 | Self::Adapter => json!({
                "LimitLoadToSessionType": "Aqua",
                "KeepAlive": {"SuccessfulExit": false},
                "ThrottleInterval": RESTART_AFTER_SECONDS,
                "ProcessType": "Interactive",
            }),
        };
        if let (Value::Object(all), Value::Object(special)) = (&mut value, special) {
            all.extend(special);
        }
        plist(&value)
    }
}

pub struct Services<'a> {
    pub system: &'a dyn System,
    pub owner: &'a Owner,
}

impl Services<'_> {
    pub fn start(&self) -> anyhow::Result<()> {
        for service in Service::ALL {
            self.start_one(service)?;
        }
        Ok(())
    }

    pub fn restart(&self, service: Service) -> anyhow::Result<()> {
        self.stop_one(service)?;
        self.start_one(service)
    }

    pub fn stop(&self) -> anyhow::Result<()> {
        for service in Service::ALL.into_iter().rev() {
            self.stop_one(service)?;
        }
        Ok(())
    }

    #[must_use]
    pub fn describe(&self, service: Service) -> Option<Running> {
        let text = self
            .system
            .run(LAUNCHCTL, &["print", &service.target(self.owner)])
            .ok()?;
        Some(Running::parse(&text))
    }

    #[must_use]
    pub fn loaded(&self) -> Vec<String> {
        Service::ALL
            .into_iter()
            .filter(|&service| self.describe(service).is_some())
            .map(|service| service.target(self.owner))
            .collect()
    }

    fn start_one(&self, service: Service) -> anyhow::Result<()> {
        if self.describe(service).is_some() {
            return Ok(());
        }
        self.system
            .run(
                LAUNCHCTL,
                &["bootstrap", &service.domain(self.owner), &service.file()],
            )
            .with_context(|| refusal(service))?;
        Ok(())
    }

    fn stop_one(&self, service: Service) -> anyhow::Result<()> {
        if self.describe(service).is_none() {
            return Ok(());
        }
        let asked = self
            .system
            .run(LAUNCHCTL, &["bootout", &service.target(self.owner)]);
        for _ in 0..STOP_ATTEMPTS {
            if self.describe(service).is_none() {
                return Ok(());
            }
            std::thread::sleep(STOP_PAUSE);
        }
        asked.with_context(|| format!("cannot stop {}", service.label()))?;
        bail!("{} does not stop", service.label())
    }
}

fn refusal(service: Service) -> String {
    let mut text = format!(
        "macOS did not start {}. A management profile, a security program or Login Items in System Settings can forbid it; the installer does not work around that",
        service.label()
    );
    if service.in_session() {
        text.push_str(". The owner must also be logged in on the screen of this Mac");
    }
    text
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Running {
    pub process: Option<u32>,
    pub runs: Option<u32>,
    pub last_exit: Option<String>,
    pub signal: Option<String>,
}

impl Running {
    fn parse(text: &str) -> Self {
        let value = |name: &str| {
            text.lines()
                .filter(|line| !line.starts_with("\t\t"))
                .filter_map(|line| line.trim().split_once(" = "))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value)
        };
        Self {
            process: value("pid").and_then(|pid| pid.parse().ok()),
            runs: value("runs").and_then(|runs| runs.parse().ok()),
            last_exit: value("last exit code").map(str::to_owned),
            signal: value("last terminating signal").map(str::to_owned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;
    use crate::host::tests::FakeHost;

    #[test]
    fn only_t3_and_the_adapter_run_in_the_session_of_the_owner() {
        let config = example();
        for service in Service::ALL {
            let text = service.definition(&config);
            assert_eq!(service.file().starts_with(AGENTS), text.contains("Aqua"));
            assert!(text.contains(CURRENT_ADMIN));
            assert!(!text.contains("EnvironmentVariables"));
        }
        assert_eq!(
            Service::T3.target(&config.owner),
            "gui/501/local.agent-node.t3"
        );
        assert_eq!(Service::Guard.domain(&config.owner), "system");
    }

    #[test]
    fn only_the_owner_can_open_the_pairing_socket_that_launchd_listens_on() {
        let text = Service::Pairing.definition(&example());
        for part in [
            "<key>UserName</key>\n  <string>owner</string>",
            "<key>SockPathMode</key>\n      <integer>384</integer>",
            "<key>SockPathOwner</key>\n      <integer>501</integer>",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(PAIRING_SOCKET.len() < 104);
    }

    #[test]
    fn the_guard_does_not_run_as_root() {
        let text = Service::Guard.definition(&example());
        assert!(text.contains("<key>UserName</key>\n  <string>_agentnode</string>"));
    }

    #[test]
    fn a_refusal_of_macos_is_explained() {
        let host = FakeHost::failing(&["print", "bootstrap gui/501"]);
        let owner = example().owner;
        let services = Services {
            system: &host,
            owner: &owner,
        };
        let error = services.start().expect_err("refused");
        assert!(error.to_string().contains("does not work around"));
        assert!(error.to_string().contains("logged in"));
    }

    #[test]
    fn the_answer_of_launchctl_is_read() {
        let text = "system/x = {\n\tactive count = 1\n\tstate = running\n\n\truns = 3\n\tpid = 77\n\tlast exit code = 1\n\tspawn = {\n\t\tpid = 5\n\t}\n}\n";
        let running = Running::parse(text);
        assert_eq!((running.process, running.runs), (Some(77), Some(3)));
        assert_eq!(running.last_exit.as_deref(), Some("1"));
    }
}
