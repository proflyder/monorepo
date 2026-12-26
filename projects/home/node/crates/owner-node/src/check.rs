use std::time::SystemTime;

use anyhow::{Context, ensure};
use node_release::finding::Finding;
use node_release::root::Root;
use node_release::system::System;

use crate::config::NodeConfig;
use crate::control::{answers, guard_answers};
use crate::discovery::is_program;
use crate::files::altered;
use crate::launch::Part;
use crate::layout::T3_POLICY;
use crate::pairing::probe;
use crate::plan::has_t3_policy;
use crate::record::{Record, supervisor};
use crate::revocation::fresh;
use crate::state::State;

const LSOF: &str = "/usr/sbin/lsof";

pub struct Check<'a> {
    pub root: &'a Root,
    pub system: &'a dyn System,
    pub config: &'a NodeConfig,
    pub now: SystemTime,
}

impl Check<'_> {
    #[must_use]
    pub fn run(&self) -> Vec<Finding> {
        let record = Record::load(self.root).unwrap_or_default();
        let mut findings = vec![self.unaltered(), self.supervised()];
        findings.extend(Part::ALL.map(|part| running(&record, part)));
        findings.push(self.listener(&record));
        findings.push(result(
            "T3 Code answers",
            answers(self.config.t3_port).map(|()| self.config.origin()),
        ));
        findings.push(result(
            "the adapter can get a pairing code",
            probe(self.root).map(|()| "a code was made and thrown away".to_owned()),
        ));
        findings.push(self.guard());
        findings.push(self.joined());
        findings.push(result(
            "the list of revoked phone keys is fresh",
            fresh(self.root, self.now).map(|count| format!("{count} keys")),
        ));
        findings.extend(self.config.agents.iter().map(|(agent, program)| {
            Finding::new(
                is_program(program),
                format!("{agent} is installed"),
                program.display().to_string(),
            )
        }));
        if has_t3_policy() {
            findings.push(Finding::manual(
                "T3 Code policy of the whole machine",
                format!("{T3_POLICY} also limits the hub"),
            ));
        }
        findings.push(Finding::manual(
            "pause",
            "open a session on the phone, let the Mac sleep past the end of the grant, wake it: the phone must be cut off",
        ));
        findings
    }

    fn unaltered(&self) -> Finding {
        let altered = altered(self.root, self.config).and_then(|altered| {
            ensure!(altered.is_empty(), "{}", altered.join(", "));
            Ok("mode and content".to_owned())
        });
        result("files are as planned and closed to other accounts", altered)
    }

    fn supervised(&self) -> Finding {
        let running = supervisor(self.root).and_then(|process| {
            let process = process.context("it is stopped: use start")?;
            Ok(format!("process {process}"))
        });
        result("the supervisor runs", running)
    }

    fn listener(&self, record: &Record) -> Finding {
        let port = format!("-iTCP:{}", self.config.t3_port);
        let listening = self
            .system
            .run(LSOF, &["-nP", "-a", &port, "-sTCP:LISTEN", "-Fpn"])
            .map_err(anyhow::Error::from)
            .and_then(|text| {
                let family: Vec<u32> = record.family.iter().map(|process| process.id).collect();
                only_listener(&text, &family, &self.config.origin())
            });
        result(
            "only T3 of the hub has the port, on loopback",
            listening.map(|()| self.config.origin()),
        )
    }

    fn guard(&self) -> Finding {
        let status = guard_answers(self.root).and_then(|text| {
            ensure!(
                text.lines()
                    .any(|line| line.split_whitespace().eq(["ready", "true"])),
                "it is not ready"
            );
            Ok("ready".to_owned())
        });
        result("the guard is ready", status)
    }

    fn joined(&self) -> Finding {
        let joined = State::load(self.root).and_then(|state| {
            ensure!(state.joined, "use join");
            Ok("joined".to_owned())
        });
        result("the relay accepted this node", joined)
    }
}

fn running(record: &Record, part: Part) -> Finding {
    let check = format!("{} runs", part.name());
    let state = record.parts.get(&part).cloned().unwrap_or_default();
    match (state.process, state.last_end) {
        (Some(process), None) => Finding::new(true, check, format!("process {}", process.id)),
        (Some(process), Some(end)) => Finding::new(
            true,
            check,
            format!(
                "process {}, start {}, before that: {end}",
                process.id, state.starts
            ),
        ),
        (None, end) => Finding::new(false, check, end.unwrap_or_else(|| "stopped".to_owned())),
    }
}

fn result(check: &str, outcome: anyhow::Result<String>) -> Finding {
    match outcome {
        Ok(detail) => Finding::new(true, check, detail),
        Err(error) => Finding::new(false, check, format!("{error:#}")),
    }
}

fn only_listener(text: &str, family: &[u32], origin: &str) -> anyhow::Result<()> {
    let mut processes = 0;
    for line in text.lines() {
        let ours = match line.split_at_checked(1) {
            Some(("p", process)) => {
                processes += 1;
                process
                    .parse()
                    .is_ok_and(|process| family.contains(&process))
            }
            Some(("n", address)) => address == origin,
            _ => true,
        };
        ensure!(
            ours,
            "the port belongs to another process or is open to the network"
        );
    }
    ensure!(processes == 1, "{processes} processes listen");
    Ok(())
}

#[cfg(test)]
mod tests {
    use node_release::finding::{Outcome, failed};
    use node_testing::system::FakeSystem;

    use super::*;
    use crate::config::tests::example;

    #[test]
    fn a_foreign_or_open_listener_is_found() {
        let origin = "127.0.0.1:3783";
        assert!(only_listener("p70\nf20\nn127.0.0.1:3783\n", &[69, 70], origin).is_ok());
        for text in [
            "p71\nf20\nn127.0.0.1:3783\n",
            "p70\nf20\nn*:3783\n",
            "p70\nf20\nn127.0.0.1:3783\np71\nf3\nn*:3783\n",
            "",
        ] {
            assert!(only_listener(text, &[70], origin).is_err(), "{text}");
        }
    }

    #[test]
    fn an_empty_folder_does_not_pass() {
        let directory = tempfile::tempdir().expect("directory");
        let mut config = example();
        config.t3_port = 1;
        for program in config.agents.values_mut() {
            *program = "/nonexistent/agent".into();
        }
        let findings = Check {
            root: &Root::at(directory.path()),
            system: &FakeSystem::default(),
            config: &config,
            now: SystemTime::now(),
        }
        .run();
        assert!(failed(&findings));
        let passed: Vec<_> = findings
            .iter()
            .filter(|finding| finding.outcome == Outcome::Pass)
            .collect();
        assert!(passed.is_empty(), "{passed:?}");
    }
}
