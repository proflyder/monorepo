use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, bail};
use node_release::system::replace_file;

use crate::config::Server;
use crate::state::Built;

const ALIAS: &str = "t3-backup-server";
const LONGEST_ANSWER: u64 = 200;
const LONGEST_MESSAGE: usize = 300;
pub(crate) const NO_ACCOUNT: &str = "No user exists for uid";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Stored(String),
    Taken(String),
}

pub struct Sender<'a> {
    pub ssh: &'a Path,
    pub server: &'a Server,
    pub key: &'a Path,
    pub known_hosts: &'a Path,
}

impl Sender<'_> {
    pub fn send(&self, copy: &Path, built: &Built) -> anyhow::Result<Answer> {
        let line = format!("{ALIAS} {}\n", self.server.host_key);
        replace_file(self.known_hosts, line.as_bytes(), 0o600, |_| Ok(()))
            .context("cannot write the host key")?;
        let mut child = self.command().spawn().context("cannot start ssh")?;
        let answer = talk(&mut child, copy, built);
        if answer.is_err() {
            let _already_ended = child.kill();
        }
        let output = child.wait_with_output().context("ssh did not end")?;
        answer?.map_or_else(|| Err(explain(&output.stderr)), |answer| parse(&answer))
    }

    fn command(&self) -> Command {
        let file = |path: &Path| {
            let path = path.display().to_string().replace('%', "%%");
            format!("\"{path}\"")
        };
        let mut command = Command::new(self.ssh);
        command
            .env_clear()
            .args(["-F", "none", "-T", "-l", &self.server.account])
            .args(["-p", &self.server.port.to_string()]);
        for option in [
            format!("IdentityFile={}", file(self.key)),
            format!("UserKnownHostsFile={}", file(self.known_hosts)),
            format!("HostKeyAlias={ALIAS}"),
            "GlobalKnownHostsFile=/dev/null".to_owned(),
            "HostKeyAlgorithms=ssh-ed25519".to_owned(),
            "StrictHostKeyChecking=yes".to_owned(),
            "UpdateHostKeys=no".to_owned(),
            "IdentitiesOnly=yes".to_owned(),
            "IdentityAgent=none".to_owned(),
            "PreferredAuthentications=publickey".to_owned(),
            "BatchMode=yes".to_owned(),
            "ClearAllForwardings=yes".to_owned(),
            "ConnectTimeout=20".to_owned(),
            "ServerAliveInterval=15".to_owned(),
            "ServerAliveCountMax=4".to_owned(),
            "LogLevel=ERROR".to_owned(),
        ] {
            command.args(["-o", &option]);
        }
        command
            .args([&self.server.host, "store"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

fn talk(child: &mut Child, copy: &Path, built: &Built) -> anyhow::Result<Option<String>> {
    let mut input = child.stdin.take().context("ssh has no input")?;
    let output = child.stdout.take().context("ssh has no output")?;
    let mut answers = BufReader::new(output);
    let mut answer = || {
        let mut line = String::new();
        let read = (&mut answers).take(LONGEST_ANSWER).read_line(&mut line)?;
        anyhow::Ok((read > 0).then(|| line.trim_end().to_owned()))
    };
    let header = format!("t3-backup 1 {} {}\n", built.bytes, built.sha256);
    if input.write_all(header.as_bytes()).is_err() {
        return answer();
    }
    let first = answer()?;
    if first.as_deref() != Some("send") {
        return Ok(first);
    }
    let sent = std::io::copy(&mut File::open(copy)?, &mut input);
    drop(input);
    match (answer()?, sent) {
        (Some(last), _) => Ok(Some(last)),
        (None, Err(error)) => Err(error).context("the connection broke while the copy was sent"),
        (None, Ok(_)) => bail!("the connection broke before the server confirmed the copy"),
    }
}

fn parse(answer: &str) -> anyhow::Result<Answer> {
    let is_day = |text: &str| {
        text.len() == 10
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-')
    };
    match answer.split_once(' ') {
        Some(("stored", day)) if is_day(day) => Ok(Answer::Stored(day.to_owned())),
        Some(("taken", day)) if is_day(day) => Ok(Answer::Taken(day.to_owned())),
        Some(("refused", reason)) => bail!("the server refused the copy: {}", plain(reason)),
        _ => bail!("the server gave an unknown answer: {}", plain(answer)),
    }
}

fn plain(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    let text = words.join(" ");
    text.chars()
        .filter(|char| !char.is_control())
        .take(LONGEST_MESSAGE)
        .collect()
}

fn explain(message: &[u8]) -> anyhow::Error {
    let message = plain(&String::from_utf8_lossy(message));
    if message.contains(NO_ACCOUNT) {
        return anyhow::anyhow!(
            "ssh cannot look up your account, because the login session the node was started in has ended: use stop, then start"
        );
    }
    if message.is_empty() {
        return anyhow::anyhow!("the server closed the connection without an answer");
    }
    anyhow::anyhow!("ssh failed: {message}")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn sent(script: &str) -> (anyhow::Result<Answer>, String) {
        let directory = tempfile::tempdir().expect("directory");
        let ssh = directory.path().join("ssh");
        let folder = directory.path().display();
        let text = format!("#!/bin/sh\ncd '{folder}'\necho \"$@\" > arguments\n{script}\n");
        std::fs::write(&ssh, text).expect("write");
        std::fs::set_permissions(&ssh, PermissionsExt::from_mode(0o700)).expect("mode");
        let copy = directory.path().join("copy");
        std::fs::write(&copy, vec![b'x'; 300_000]).expect("copy");
        let built = Built {
            day: "2026-03-01".to_owned(),
            bytes: 300_000,
            sha256: "ab".repeat(32),
            threads: 1,
            missing: 0,
        };
        let sender = Sender {
            ssh: &ssh,
            server: &Server::new("192.0.2.27", "ssh-ed25519 AAAA").expect("server"),
            key: &directory.path().join("a key"),
            known_hosts: &directory.path().join("known_hosts"),
        };
        let answer = sender.send(&copy, &built);
        let arguments = std::fs::read_to_string(directory.path().join("arguments"));
        (answer, arguments.expect("arguments"))
    }

    fn error(script: &str) -> String {
        format!("{:#}", sent(script).0.expect_err("refused"))
    }

    #[test]
    fn the_copy_goes_out_after_the_server_agrees() {
        let script = "PATH=/usr/bin:/bin; read -r line; echo send; [ $(wc -c) -eq 300000 ] && echo stored 2026-03-01";
        let (answer, arguments) = sent(script);
        assert_eq!(
            answer.expect("sent"),
            Answer::Stored("2026-03-01".to_owned())
        );
        for part in [
            "-F none",
            "StrictHostKeyChecking=yes",
            "IdentityAgent=none",
            "192.0.2.27 store",
        ] {
            assert!(arguments.contains(part), "{part}");
        }
        let taken = sent("read -r line; echo taken 2026-03-01")
            .0
            .expect("taken");
        assert_eq!(taken, Answer::Taken("2026-03-01".to_owned()));
    }

    #[test]
    fn every_failure_has_a_reason() {
        assert!(error("read -r line; echo refused no space").contains("no space"));
        assert!(error("echo hello").contains("unknown answer"));
        assert!(error("read -r line; echo send").contains("connection broke"));
        assert!(
            error("echo Connection refused >&2; exit 255")
                .contains("ssh failed: Connection refused")
        );
        assert!(error("exit 1").contains("without an answer"));
        let ended = error("echo No user exists for uid 501 >&2; exit 255");
        assert!(ended.contains("login session") && ended.contains("use stop, then start"));
    }
}
