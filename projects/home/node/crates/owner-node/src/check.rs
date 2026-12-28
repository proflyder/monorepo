use std::time::SystemTime;

use anyhow::{Context, ensure};
use node_release::finding::Finding;
use node_release::root::Root;
use node_release::system::System;

use crate::assistant::switch::Switch;
use crate::assistant::targets::load;
use crate::config::NodeConfig;
use crate::control::{answers, guard_answers};
use crate::discovery::is_program;
use crate::files::altered;
use crate::launch::Part;
use crate::layout::{MACHINE, T3_POLICY};
use crate::pairing::{Door, probe};
use crate::plan::has_t3_policy;
use crate::record::{Record, supervisor};
use crate::revocation::fresh;
use crate::state::State;
use crate::system::port::only_listener;

pub const SESSION_ENDED: &str = "the login session the node was started in has ended, so ssh and the logins of the agents fail: use stop, then start";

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
        findings.extend(record.session_ended.map(session));
        findings.extend(Part::ALWAYS.map(|part| running(&record, part)));
        findings.extend(self.assistant(&record));
        #[cfg(unix)]
        if crate::backup::is_on(self.root) {
            findings.extend(Part::BACKUP.map(|part| running(&record, part)));
            findings.push(crate::backup::finding(self.root));
        }
        findings.push(self.listener(&record));
        findings.push(self.t3());
        findings.push(result(
            "the adapter can get a pairing code",
            probe(self.root, Door::Signals).map(|()| "a code was made and thrown away".to_owned()),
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
            format!(
                "open a session on the phone, let the {MACHINE} sleep past the end of the grant, wake it: the phone must be cut off"
            ),
        ));
        findings
    }

    fn assistant(&self, record: &Record) -> Vec<Finding> {
        match Switch::read(self.root) {
            Ok(Switch::Off) => Vec::new(),
            Ok(Switch::On) => {
                let mut findings: Vec<_> = Part::ASSISTANT.map(|part| running(record, part)).into();
                findings.push(result(
                    "the targets of the assistants are readable",
                    load(self.root).map(|list| format!("{} clients", list.clients.len())),
                ));
                findings.push(result(
                    "the adapter for assistants can get a pairing code",
                    probe(self.root, Door::Tasks)
                        .map(|()| "a code was made and thrown away".to_owned()),
                ));
                findings
            }
            Ok(Switch::Ending) => vec![Finding::new(
                false,
                "the assistant is on or off",
                "it was switched off but did not end: run `assistant off` again",
            )],
            Err(error) => vec![result("the assistant is on or off", Err(error))],
        }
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
        let family: Vec<u32> = record.family.iter().map(|process| process.id).collect();
        let listening = only_listener(self.system, self.config.t3_port, &family);
        result(
            "only T3 of the hub has the port, on loopback",
            listening.map(|()| self.config.origin()),
        )
    }

    fn t3(&self) -> Finding {
        let answer = answers(self.config.t3_port).map(|()| self.config.origin());
        #[cfg(unix)]
        let answer = answer.map_err(|error| {
            crate::system::autostart::explain(self.root, &self.config.owner.home, error)
        });
        result("T3 Code answers", answer)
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

fn session(ended: bool) -> Finding {
    let detail = if ended { SESSION_ENDED } else { "it is known" };
    Finding::new(!ended, "the node knows the account of its owner", detail)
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

#[cfg(test)]
mod tests {
    use node_release::finding::{Outcome, failed};
    use node_testing::system::FakeSystem;

    use super::*;
    use crate::config::tests::example;

    #[test]
    fn an_empty_folder_does_not_pass() {
        let directory = tempfile::tempdir().expect("directory");
        let mut config = example();
        config.t3_port = 1;
        for program in config.agents.values_mut() {
            *program = directory.path().join("missing");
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
