use std::io::Write;
use std::path::Path;

use anyhow::Context;

use crate::config::NodeConfig;
use crate::confinement;
use crate::instance::Instance;
use crate::layout::{CURRENT_ADMIN, GUARD_BINARY, GUARD_CONFIG, PRODUCT};
use crate::state::State;
use node_release::bundle::stage::{Source, verify};
use node_release::finding::Finding;
use node_release::provenance::Provenance;
use node_release::root::Root;
use node_release::system::System;

const TCP_TABLES: &[&str] = &["/proc/net/tcp", "/proc/net/tcp6"];
const LISTENING: &str = "0A";
const LOOPBACK_V4: &str = "7F";
const LOOPBACK_V6: &str = "00000000000000000000000001000000";
const EFFECTIVE: &[(&str, &str)] = &[
    ("NoNewPrivileges", "yes"),
    ("ProtectSystem", "strict"),
    ("ProtectHome", "yes"),
    ("CapabilityBoundingSet", ""),
];

pub struct Acceptance<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
    pub provenance: &'a dyn Provenance,
    pub config: &'a NodeConfig,
    pub bundle: Option<Source<'a>>,
}

impl Acceptance<'_> {
    pub fn run(&self, state: &State) -> anyhow::Result<Vec<Finding>> {
        let mut findings = Vec::new();
        for instance in state.enabled() {
            findings.extend(self.instance(instance));
        }
        findings.push(self.guard_config());
        findings.push(self.firewall());
        findings.push(self.listeners()?);
        findings.extend(self.altered_bundle()?);
        findings.extend(by_hand());
        Ok(findings)
    }

    fn instance(&self, instance: Instance) -> Vec<Finding> {
        let mut findings = self.effective(instance);
        findings.extend(self.probe(instance, "app", |probe| {
            let arguments = confinement::arguments(self.root, instance, false, probe)?;
            Ok(("systemd-run", arguments))
        }));
        for (user, position) in [
            (instance.user(), "host"),
            ("nobody", "host"),
            ("node-guard", "guard"),
        ] {
            findings.extend(self.probe(instance, position, |probe| {
                let mut arguments = ["-u", user, "--"].map(str::to_owned).to_vec();
                arguments.extend_from_slice(probe);
                Ok(("runuser", arguments))
            }));
        }
        findings
    }

    fn probe(
        &self,
        instance: Instance,
        position: &str,
        wrap: impl FnOnce(&[String]) -> anyhow::Result<(&'static str, Vec<String>)>,
    ) -> Vec<Finding> {
        let result =
            wrap(&self.probe_command(instance, position)).and_then(|(program, arguments)| {
                let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
                let output = self.system.run(program, &arguments)?;
                let findings: Vec<Finding> =
                    serde_json::from_str(&output).context("the probe gave no result")?;
                anyhow::ensure!(!findings.is_empty(), "the probe checked nothing");
                Ok(findings)
            });
        let label = |text: &str| format!("{instance}, {position}: {text}");
        match result {
            Ok(findings) => findings
                .into_iter()
                .map(|finding| Finding {
                    check: label(&finding.check),
                    ..finding
                })
                .collect(),
            Err(error) => vec![Finding::new(false, label("probe"), format!("{error:#}"))],
        }
    }

    fn probe_command(&self, instance: Instance, position: &str) -> Vec<String> {
        let mut command: Vec<_> = [
            CURRENT_ADMIN,
            "probe",
            "--position",
            position,
            "--instance",
            instance.name(),
        ]
        .map(str::to_owned)
        .to_vec();
        for agent in self.config.agents_of(instance) {
            command.extend(["--agent".to_owned(), agent.to_string()]);
        }
        if let Some(host) = &self.config.private_probe_host {
            command.extend(["--private-host".to_owned(), host.clone()]);
        }
        let repository = self.config.repositories(instance).first();
        if let (Some(_), Some(repository)) = (&self.config.github_app, repository) {
            command.extend(["--repository".to_owned(), repository.clone()]);
        }
        command
    }

    fn effective(&self, instance: Instance) -> Vec<Finding> {
        let unit = instance.t3_service();
        EFFECTIVE
            .iter()
            .map(|(property, expected)| {
                let check = format!("{unit}: {property}");
                let argument = format!("--property={property}");
                match self
                    .system
                    .run("systemctl", &["show", "--value", &argument, &unit])
                {
                    Ok(value) => Finding::new(value.trim() == *expected, check, value.trim()),
                    Err(error) => Finding::new(false, check, error.to_string()),
                }
            })
            .collect()
    }

    fn guard_config(&self) -> Finding {
        let result = self
            .system
            .run(GUARD_BINARY, &["check-config", GUARD_CONFIG]);
        let detail = result
            .as_ref()
            .err()
            .map_or_else(|| "accepted".to_owned(), ToString::to_string);
        Finding::new(
            result.is_ok(),
            "the guard accepts its configuration",
            detail,
        )
    }

    fn firewall(&self) -> Finding {
        let check = "firewall is loaded and drops by default";
        match self.system.run("nft", &["list", "table", "inet", "node"]) {
            Ok(rules) => {
                let drops = rules.matches("policy drop;").count();
                Finding::new(drops == 3, check, format!("{drops} of 3 chains"))
            }
            Err(error) => Finding::new(false, check, error.to_string()),
        }
    }

    fn listeners(&self) -> anyhow::Result<Finding> {
        let mut open = Vec::new();
        for table in TCP_TABLES {
            match std::fs::read_to_string(self.root.path(table)) {
                Ok(text) => open.extend(open_listeners(&text)),
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && table.ends_with('6') => {}
                Err(error) => return Err(error).context("cannot list the listeners"),
            }
        }
        let detail = if open.is_empty() {
            "none".to_owned()
        } else {
            format!("ports {open:?}")
        };
        Ok(Finding::new(
            open.is_empty(),
            "no listener outside loopback",
            detail,
        ))
    }

    fn altered_bundle(&self) -> anyhow::Result<Vec<Finding>> {
        let Some(source) = self.bundle else {
            return Ok(vec![Finding::manual(
                "an altered bundle is refused",
                "run again with --bundle and --attestation",
            )]);
        };
        let original = verify(&source, self.provenance);
        let directory = self.root.path(crate::layout::INCOMING);
        node_release::system::remove_if_present(&directory)?;
        std::fs::create_dir(&directory)?;
        let altered = self.verify_altered(&source, &directory);
        node_release::system::remove_if_present(&directory)?;
        Ok(vec![
            Finding::new(
                original.is_ok(),
                "a released bundle is accepted",
                original.map_or_else(|error| format!("{error:#}"), |version| version.to_string()),
            ),
            Finding::new(
                !altered?,
                "an altered bundle is refused",
                "one byte was added",
            ),
        ])
    }

    fn verify_altered(&self, source: &Source<'_>, directory: &Path) -> anyhow::Result<bool> {
        let path = directory.join(source.name()?);
        std::fs::copy(source.bundle, &path)?;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(&[0])?;
        let altered = Source {
            product: &PRODUCT,
            bundle: &path,
            attestation: source.attestation,
        };
        Ok(verify(&altered, self.provenance).is_ok())
    }
}

fn open_listeners(table: &str) -> Vec<u16> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let (address, port) = fields.next()?.split_once(':')?;
            let listening = fields.nth(1)? == LISTENING;
            let loopback =
                (address.len() == 8 && address.ends_with(LOOPBACK_V4)) || address == LOOPBACK_V6;
            (listening && !loopback)
                .then(|| u16::from_str_radix(port, 16).ok())
                .flatten()
        })
        .collect()
}

fn by_hand() -> [Finding; 4] {
    [
        Finding::manual(
            "Git token: a workflow change and a merge to the deploy branch are refused",
            "runbook, GitHub App",
        ),
        Finding::manual(
            "a failed update returns to the old version and database",
            "node-admin update --drill",
        ),
        Finding::manual(
            "no byte reaches T3 after a pause past the end of a grant",
            "runbook, pause test",
        ),
        Finding::manual(
            "nothing but projects is left after uninstall",
            "node-admin leftovers",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use node_release::finding::{Outcome, failed};

    use super::*;
    use crate::config::tests::example;
    use crate::layout::{STATE_DIRECTORY, UNITS};
    use node_release::agent::Agent;
    use node_release::system::CommandError;
    use node_testing::workshop::Workshop;
    use node_testing::workshop::{FakeProvenance, signed};

    struct Scripted {
        probe: &'static str,
        rules: &'static str,
    }

    impl System for Scripted {
        fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
            let answer = match program {
                "nft" => self.rules,
                "systemctl" if arguments.contains(&"--property=ProtectSystem") => "strict\n",
                "systemctl" if arguments.contains(&"--property=CapabilityBoundingSet") => "\n",
                "systemctl" => "yes\n",
                _ => self.probe,
            };
            Ok(answer.to_owned())
        }

        fn own(&self, _: &Path, _: u32, _: u32) -> std::io::Result<()> {
            Ok(())
        }
    }

    const GOOD: Scripted = Scripted {
        probe: r#"[{"outcome":"PASS","check":"a","detail":"b"}]"#,
        rules: "policy drop; policy drop; policy drop;",
    };
    const HEADER: &str = "  sl  local_address rem_address   st\n";

    fn check(system: &Scripted, tcp: &str, altered_passes: bool) -> Vec<Finding> {
        struct AcceptAll;
        impl Provenance for AcceptAll {
            fn check(&self, _: &str, _: &str, _: &[u8]) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        for path in [UNITS, STATE_DIRECTORY, "/proc/net"] {
            std::fs::create_dir_all(root.path(path)).expect("create");
        }
        let unit = format!("{UNITS}/node-t3-owner.service");
        std::fs::write(root.path(&unit), "[Service]\nUser=node-agent\n").expect("unit");
        std::fs::write(root.path("/proc/net/tcp"), format!("{HEADER}{tcp}")).expect("table");
        let workshop = Workshop::new(&PRODUCT);
        let bundle = workshop.pack("0.1.0").expect("pack");
        let attestation = signed(&bundle);
        let strict = FakeProvenance { accepts: true };
        let config = example();
        Acceptance {
            root: &root,
            system,
            provenance: if altered_passes { &AcceptAll } else { &strict },
            config: &config,
            bundle: Some(Source {
                product: &PRODUCT,
                bundle: &bundle,
                attestation: &attestation,
            }),
        }
        .run(&State::default())
        .expect("run")
    }

    #[test]
    fn a_good_node_passes_and_names_the_manual_checks() {
        let findings = check(&GOOD, "", false);
        assert!(!failed(&findings), "{findings:#?}");
        let manual = findings
            .iter()
            .filter(|finding| finding.outcome == Outcome::Manual);
        assert_eq!(manual.count(), 4);
    }

    #[test]
    fn every_single_failure_fails_the_run() {
        let open = "0: 00000000:0016 00000000:0000 0A\n";
        assert!(failed(&check(&GOOD, open, false)));
        assert!(failed(&check(&GOOD, "", true)));
        for probe in [r#"[{"outcome":"FAIL","check":"a","detail":"b"}]"#, "[]", ""] {
            assert!(
                failed(&check(&Scripted { probe, ..GOOD }, "", false)),
                "{probe}"
            );
        }
        for rules in ["", "policy accept; policy drop; policy drop;"] {
            assert!(
                failed(&check(&Scripted { rules, ..GOOD }, "", false)),
                "{rules}"
            );
        }
        assert!(failed(&[]));
    }

    #[test]
    fn a_probe_knows_the_agents_of_its_instance() {
        let mut config = example();
        let mut agents = |chosen: &[Agent], instance| {
            config.agents = chosen.to_vec();
            let command = Acceptance {
                root: &Root::system(),
                system: &GOOD,
                provenance: &FakeProvenance { accepts: true },
                config: &config,
                bundle: None,
            }
            .probe_command(instance, "app")
            .join(" ");
            (
                command.contains("--agent claude"),
                command.contains("--agent codex"),
            )
        };
        assert_eq!(agents(&Agent::ALL, Instance::Owner), (true, true));
        assert_eq!(agents(&Agent::ALL, Instance::Assistant), (true, false));
        assert_eq!(agents(&[Agent::Codex], Instance::Owner), (false, true));
    }

    #[test]
    fn listeners_on_loopback_are_ignored() {
        let table = format!(
            "{HEADER}0: 3500007F:0035 00000000:0000 0A\n1: 0A00000A:0050 0A00000B:1000 01\n2: 00000000:0016 00000000:0000 0A\n3: {LOOPBACK_V6}:0016 0:0 0A\n4: 00000000000000000000000000000000:0050 0:0 0A\n"
        );
        assert_eq!(open_listeners(&table), [22, 80]);
        assert!(open_listeners("").is_empty());
    }
}
