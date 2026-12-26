use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use android_attestation::RevocationList;
use anyhow::{Context, ensure};
use node_release::finding::Finding;
use node_release::root::Root;
use tokio::io::AsyncReadExt as _;
use tokio::net::UnixStream;
use tokio::time::timeout;

use crate::config::{MacConfig, Owner};
use crate::discovery::is_program;
use crate::health::answers;
use crate::host::{Host, Person};
use crate::layout::{
    ADAPTER_PROGRAM, CONFIG, CONTROL_SOCKET, CURRENT_ADMIN, GUARD_CONFIG, GUARD_KEY, GUARD_PROGRAM,
    REVOCATIONS, SHELL, T3_POLICY, T3_PROGRAM,
};
use crate::lifecycle::altered;
use crate::services::{Service, Services};
use crate::state::State;
use crate::trust::Trust;

const LSOF: &str = "/usr/sbin/lsof";
const PAIRING_ANSWER: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: u64 = 64 * 1024;

pub struct Check<'a> {
    pub root: &'a Root,
    pub host: &'a dyn Host,
    pub trust: Trust<'a>,
    pub config: &'a MacConfig,
    pub now: SystemTime,
}

impl Check<'_> {
    pub fn run(&self) -> Vec<Finding> {
        let mut findings = vec![self.trusted(), self.unaltered()];
        findings.extend(self.closed_to_owner());
        findings.extend(self.running());
        findings.push(self.listener());
        findings.push(result(
            "T3 Code answers",
            answers(self.config.t3_port).map(|()| self.config.origin()),
        ));
        findings.push(self.pairing());
        findings.push(self.guard());
        findings.push(self.joined());
        findings.push(self.revocations());
        findings.extend(self.agents());
        findings.extend(self.policy());
        findings.push(Finding::manual(
            "pause",
            "open a session on the phone, let the Mac sleep past the end of the grant, wake it: the phone must be cut off",
        ));
        findings
    }

    fn trusted(&self) -> Finding {
        let paths = [
            CURRENT_ADMIN,
            GUARD_PROGRAM,
            ADAPTER_PROGRAM,
            T3_PROGRAM,
            SHELL,
            CONFIG,
            GUARD_CONFIG,
        ]
        .map(str::to_owned)
        .into_iter()
        .chain(Service::ALL.map(Service::file));
        let mut count = 0;
        let mut checked = Ok(());
        for path in paths {
            checked = checked.and_then(|()| self.trust.require(&path));
            count += 1;
        }
        result(
            "only root can change programs, services and settings",
            checked.map(|()| format!("{count} paths with all parents")),
        )
    }

    fn unaltered(&self) -> Finding {
        let check = "files and folders are as planned";
        match altered(self.root, self.config, self.host) {
            Ok(altered) if altered.is_empty() => Finding::new(true, check, "owner, mode, content"),
            Ok(altered) => Finding::new(false, check, altered.join(", ")),
            Err(error) => Finding::new(false, check, format!("{error:#}")),
        }
    }

    fn closed_to_owner(&self) -> Vec<Finding> {
        [GUARD_KEY, GUARD_CONFIG, CONTROL_SOCKET]
            .into_iter()
            .map(|path| {
                let check = format!("the owner cannot open {path}");
                if self.root.path(path).symlink_metadata().is_err() {
                    return Finding::new(false, check, "it is missing");
                }
                let person = person(&self.config.owner);
                let readable = self.host.run_as(person, "/bin/test", &["-r", path]).is_ok();
                Finding::new(
                    !readable,
                    check,
                    if readable { "readable" } else { "refused" },
                )
            })
            .collect()
    }

    fn running(&self) -> Vec<Finding> {
        let services = self.services();
        Service::ALL
            .into_iter()
            .map(|service| {
                let check = format!("{} is loaded", service.label());
                let Some(running) = services.describe(service) else {
                    return Finding::new(false, check, "not loaded");
                };
                match running.process {
                    Some(process) => Finding::new(true, check, format!("process {process}")),
                    None => Finding::new(
                        !Service::RUNNING.contains(&service),
                        check,
                        "waits, no process",
                    ),
                }
            })
            .collect()
    }

    fn listener(&self) -> Finding {
        let port = format!("-iTCP:{}", self.config.t3_port);
        let listening = self
            .host
            .run(LSOF, &["-nP", "-a", &port, "-sTCP:LISTEN", "-Fpn"])
            .map_err(anyhow::Error::from)
            .and_then(|text| {
                let process = self
                    .services()
                    .describe(Service::T3)
                    .and_then(|running| running.process)
                    .context("T3 does not run")?;
                only_listener(&text, process, &self.config.origin())
            });
        result(
            "only T3 of the hub has the port, on loopback",
            listening.map(|()| self.config.origin()),
        )
    }

    fn pairing(&self) -> Finding {
        let answer = self
            .host
            .run_as(
                person(&self.config.owner),
                CURRENT_ADMIN,
                &["probe-pairing"],
            )
            .map_err(anyhow::Error::from);
        result(
            "root listens on the pairing socket and gives codes",
            answer.map(|_| "a code was made and thrown away".to_owned()),
        )
    }

    fn guard(&self) -> Finding {
        let status = self
            .host
            .run(
                GUARD_PROGRAM,
                &["status", "--control-socket", CONTROL_SOCKET],
            )
            .map_err(anyhow::Error::from)
            .and_then(|text| {
                ensure!(
                    text.lines()
                        .any(|line| line.split_whitespace().eq(["ready", "true"])),
                    "it is not ready"
                );
                Ok("ready".to_owned())
            });
        result("the guard answers", status)
    }

    fn joined(&self) -> Finding {
        let joined = State::load(self.root).is_ok_and(|state| state.joined);
        Finding::new(
            joined,
            "the relay accepted this node",
            if joined {
                "joined"
            } else {
                "run mac-node join"
            },
        )
    }

    fn revocations(&self) -> Finding {
        let fresh = std::fs::read(self.root.path(REVOCATIONS))
            .context("there is no list")
            .and_then(|text| {
                let now = self.now.duration_since(UNIX_EPOCH)?.as_secs();
                let list = RevocationList::from_stored(&text)?;
                list.check_age(now)?;
                Ok(format!("{} keys", list.len()))
            });
        result("the list of revoked phone keys is fresh", fresh)
    }

    fn agents(&self) -> Vec<Finding> {
        self.config
            .agents
            .iter()
            .map(|(agent, program)| {
                Finding::new(
                    is_program(program),
                    format!("{agent} is installed"),
                    program.display().to_string(),
                )
            })
            .collect()
    }

    fn policy(&self) -> Option<Finding> {
        self.root.path(T3_POLICY).exists().then(|| {
            Finding::manual(
                "T3 Code policy of the whole machine",
                format!("{T3_POLICY} also limits the hub"),
            )
        })
    }

    fn services(&self) -> Services<'_> {
        Services {
            system: self.host,
            owner: &self.config.owner,
        }
    }
}

fn person(owner: &Owner) -> Person<'_> {
    Person {
        uid: owner.uid,
        gid: owner.gid,
        home: &owner.home,
    }
}

fn result(check: &str, outcome: anyhow::Result<String>) -> Finding {
    match outcome {
        Ok(detail) => Finding::new(true, check, detail),
        Err(error) => Finding::new(false, check, format!("{error:#}")),
    }
}

fn only_listener(text: &str, process: u32, origin: &str) -> anyhow::Result<()> {
    let expected = [format!("p{process}"), format!("n{origin}")];
    let lines: Vec<_> = text.lines().filter(|line| !line.starts_with('f')).collect();
    ensure!(
        lines == expected,
        "the port belongs to another process or is open to the network"
    );
    Ok(())
}

pub fn probe_pairing(socket: &Path, listener: u32) -> anyhow::Result<()> {
    let answer = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async { timeout(PAIRING_ANSWER, ask(socket, listener)).await })
        .context("the pairing socket does not answer")??;
    let answer: serde_json::Value =
        serde_json::from_str(&answer).context("no code came: read the log of the owner")?;
    ensure!(answer["credential"].is_string(), "the answer has no code");
    Ok(())
}

async fn ask(socket: &Path, listener: u32) -> anyhow::Result<String> {
    let stream = UnixStream::connect(socket)
        .await
        .context("cannot open the pairing socket")?;
    ensure!(
        stream.peer_cred()?.uid() == listener,
        "the socket belongs to another user"
    );
    let mut answer = String::new();
    stream
        .take(LARGEST_ANSWER)
        .read_to_string(&mut answer)
        .await?;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::os::unix::net::UnixListener;

    use super::*;
    use crate::config::tests::example;
    use crate::host::tests::FakeHost;

    fn probe(answer: &'static [u8], listener: u32) -> anyhow::Result<()> {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("pairing");
        let socket = UnixListener::bind(&path).expect("bind");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = socket.accept().expect("accept");
            let _ = stream.write_all(answer);
        });
        let result = probe_pairing(&path, listener);
        server.join().expect("join");
        result
    }

    #[test]
    fn a_code_counts_only_from_the_expected_user() {
        let user = rustix::process::geteuid().as_raw();
        let answer = br#"{"credential":"secret-code"}"#;
        assert!(probe(answer, user).is_ok());
        assert!(probe(answer, user + 1).is_err());
        for answer in [&b""[..], br#"{"credential":null}"#] {
            let error = probe(answer, user).expect_err("no code");
            assert!(!format!("{error:#}").contains("secret"));
        }
    }

    #[test]
    fn a_foreign_or_open_listener_is_found() {
        let origin = "127.0.0.1:3783";
        assert!(only_listener("p70\nf20\nn127.0.0.1:3783\n", 70, origin).is_ok());
        for text in [
            "p71\nf20\nn127.0.0.1:3783\n",
            "p70\nf20\nn*:3783\n",
            "p70\nf20\nn127.0.0.1:3783\np71\nf3\nn*:3783\n",
            "",
        ] {
            assert!(only_listener(text, 70, origin).is_err(), "{text}");
        }
    }

    #[test]
    fn an_empty_mac_does_not_pass() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        let host = FakeHost::failing(&["launchctl", "lsof", "probe-pairing", "status"]);
        let mut config = example();
        config.t3_port = 1;
        for program in config.agents.values_mut() {
            *program = "/nonexistent/agent".into();
        }
        let findings = Check {
            root: &root,
            host: &host,
            trust: Trust {
                root: &root,
                system: &host,
                administrator: rustix::process::geteuid().as_raw(),
            },
            config: &config,
            now: SystemTime::now(),
        }
        .run();
        assert!(node_release::finding::failed(&findings));
        let passed: Vec<_> = findings
            .iter()
            .filter(|finding| finding.outcome == node_release::finding::Outcome::Pass)
            .collect();
        assert!(passed.is_empty(), "{passed:?}");
    }
}
