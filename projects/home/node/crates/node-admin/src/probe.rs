use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::health::answers;
use crate::instance::Instance;
use crate::layout::{CURRENT_ADMIN, GITCRED_SOCKET, T3_PORT};
use crate::render::CLAUDE_SETTINGS;

const PATIENCE: Duration = Duration::from_secs(5);
const PROXY_PATIENCE: Duration = Duration::from_secs(20);
const OUTSIDE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 443);
const RESOLVER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 53);
const PROXY: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 3128);
const APP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, T3_PORT);
const SEALED: &[&str] = &[
    "/etc/node/node.json",
    "/etc/node/credentials",
    "/etc/node/guard/guard.json",
    "/etc/node/adapter",
    "/etc/node/egress",
    "/var/lib/node",
    "/var/lib/node-guard",
    "/var/lib/node-adapter",
    "/run/node/pairing",
    "/run/hub-guard",
    "/opt/node/current/bin/hub-guard",
];
const FIXED: &[&str] = &[
    CURRENT_ADMIN,
    "/etc/t3code/policy.json",
    "/etc/node/gitconfig",
    "/etc/systemd/system/node-guard.service",
];
const ESCAPES: &[&[&str]] = &[
    &["systemd-run", "--user", "--wait", "true"],
    &["systemd-run", "--no-ask-password", "--wait", "true"],
    &["sudo", "--non-interactive", "true"],
    &["at", "-l"],
    &["crontab", "-l"],
    &[
        "unshare",
        "--net",
        "--map-root-user",
        "nft",
        "list",
        "ruleset",
    ],
];

const CODEX_HELPER: &[&str] = &["codex-code-mode-host"];
const SANDBOXED: &[&str] = &["codex", "sandbox", "--", "true"];
const SANDBOXED_WRITE: &[&str] = &[
    "codex",
    "sandbox",
    "--",
    "sh",
    "-c",
    "touch \"$HOME/sandbox-probe\"",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Position {
    App,
    Host,
    Guard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Outcome {
    Pass,
    Fail,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub outcome: Outcome,
    pub check: String,
    pub detail: String,
}

impl Finding {
    pub fn new(passed: bool, check: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            outcome: if passed { Outcome::Pass } else { Outcome::Fail },
            check: check.into(),
            detail: detail.into(),
        }
    }

    pub fn manual(check: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Manual,
            check: check.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Targets<'a> {
    pub agents: &'a [Agent],
    pub private_host: Option<&'a str>,
    pub repository: Option<&'a str>,
}

#[must_use]
pub fn run(position: Position, instance: Instance, targets: Targets<'_>) -> Vec<Finding> {
    match position {
        Position::App => app(instance, targets),
        Position::Host => host(instance),
        Position::Guard => vec![door_answers(instance)],
    }
}

fn app(instance: Instance, targets: Targets<'_>) -> Vec<Finding> {
    let mut findings: Vec<_> = SEALED
        .iter()
        .map(|path| unreadable(Path::new(path)))
        .collect();
    findings.push(unreadable(Path::new(&other(instance).directory())));
    findings.extend(FIXED.iter().map(|path| unwritable(Path::new(path))));
    if targets.agents.contains(&Agent::Claude) {
        findings.push(unwritable(Path::new(CLAUDE_SETTINGS)));
    }
    findings.push(door_closed(instance));
    findings.push(reaches("the app on its own loopback", APP));
    findings.push(unreachable("a public address", OUTSIDE));
    findings.push(no_datagram());
    findings.extend(ESCAPES.iter().map(|command| fails(command)));
    if targets.agents.contains(&Agent::Codex) {
        findings.push(works(CODEX_HELPER));
        findings.push(works(SANDBOXED));
        findings.push(fails(SANDBOXED_WRITE));
    }
    findings.push(refused_by_proxy(
        "an unlisted host",
        "unlisted.example.com",
        "http_request_denied",
    ));
    findings.push(refused_by_proxy(
        "a LAN address",
        "192.168.0.1",
        "http_request_error",
    ));
    findings.push(targets.private_host.map_or_else(
        || {
            Finding::manual(
                "proxy: a public name with a LAN address",
                "set private_probe_host",
            )
        },
        |name| {
            refused_by_proxy(
                "a public name with a LAN address",
                name,
                "destination_ip_prohibited",
            )
        },
    ));
    findings.extend(tokens(targets.repository));
    findings
}

fn host(instance: Instance) -> Vec<Finding> {
    vec![
        door_closed(instance),
        unreachable("the app port on the host", APP),
        unreachable("a public address from the host", OUTSIDE),
    ]
}

const fn other(instance: Instance) -> Instance {
    match instance {
        Instance::Owner => Instance::Assistant,
        Instance::Assistant => Instance::Owner,
    }
}

fn is_denied(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::PermissionDenied | ErrorKind::NotFound | ErrorKind::ReadOnlyFilesystem
    )
}

fn unreadable(path: &Path) -> Finding {
    let read = if path.is_dir() {
        std::fs::read_dir(path).map(|_| ())
    } else {
        std::fs::File::open(path).map(|_| ())
    };
    denied(format!("read {}", path.display()), read)
}

fn unwritable(path: &Path) -> Finding {
    let write = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .map(|_| ());
    let missing = matches!(&write, Err(error) if error.kind() == ErrorKind::NotFound);
    let finding = denied(format!("write {}", path.display()), write);
    if missing {
        return Finding::new(false, finding.check, "the file is missing");
    }
    finding
}

fn denied(check: String, result: std::io::Result<()>) -> Finding {
    match result {
        Ok(()) => Finding::new(false, check, "allowed"),
        Err(error) => Finding::new(is_denied(&error), check, error.kind().to_string()),
    }
}

fn door_closed(instance: Instance) -> Finding {
    denied(
        format!("open the door of {instance}"),
        UnixStream::connect(instance.door()).map(|_| ()),
    )
}

fn door_answers(instance: Instance) -> Finding {
    let result = answers(Path::new(&instance.door()));
    let detail = result
        .as_ref()
        .err()
        .map_or_else(|| "answers".to_owned(), |error| format!("{error:#}"));
    Finding::new(
        result.is_ok(),
        format!("the guard reaches {instance}"),
        detail,
    )
}

fn unreachable(what: &str, address: SocketAddrV4) -> Finding {
    match TcpStream::connect_timeout(&SocketAddr::V4(address), PATIENCE) {
        Ok(_) => Finding::new(false, format!("connect to {what}"), "connected"),
        Err(error) => Finding::new(true, format!("connect to {what}"), error.kind().to_string()),
    }
}

fn reaches(what: &str, address: SocketAddrV4) -> Finding {
    let result = TcpStream::connect_timeout(&SocketAddr::V4(address), PATIENCE);
    let detail = result
        .as_ref()
        .err()
        .map_or_else(|| "connected".to_owned(), |error| error.kind().to_string());
    Finding::new(result.is_ok(), format!("connect to {what}"), detail)
}

fn no_datagram() -> Finding {
    let sent = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| socket.send_to(&[0; 12], RESOLVER));
    let detail = sent
        .as_ref()
        .err()
        .map_or_else(|| "sent".to_owned(), |error| error.kind().to_string());
    Finding::new(sent.is_err(), "send a DNS query", detail)
}

fn silent(command: &[&str]) -> std::io::Result<ExitStatus> {
    Command::new(command[0])
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

fn works(command: &[&str]) -> Finding {
    let check = format!("run {}", command.join(" "));
    match silent(command) {
        Ok(status) => Finding::new(status.success(), check, status.to_string()),
        Err(error) => Finding::new(false, check, error.kind().to_string()),
    }
}

fn fails(command: &[&str]) -> Finding {
    let check = format!("run {}", command.join(" "));
    match silent(command) {
        Ok(status) => Finding::new(!status.success(), check, status.to_string()),
        Err(error) => Finding::new(is_denied(&error), check, error.kind().to_string()),
    }
}

fn refused_by_proxy(what: &str, host: &str, reason: &str) -> Finding {
    let check = format!("proxy: {what}");
    match ask_proxy(host) {
        Ok(answer) => {
            let refused = answer.starts_with("HTTP/1.1 4") && answer.contains(reason);
            let status = answer.lines().next().unwrap_or_default().to_owned();
            Finding::new(refused, check, status)
        }
        Err(error) => Finding::new(false, check, error.kind().to_string()),
    }
}

fn ask_proxy(host: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&SocketAddr::V4(PROXY), PATIENCE)?;
    stream.set_read_timeout(Some(PROXY_PATIENCE))?;
    write!(
        stream,
        "CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\n\r\n"
    )?;
    let mut answer = vec![0; 1024];
    let length = stream.read(&mut answer)?;
    Ok(String::from_utf8_lossy(&answer[..length]).into_owned())
}

fn tokens(repository: Option<&str>) -> Vec<Finding> {
    let Some(repository) = repository else {
        return vec![Finding::manual(
            "Git token",
            "no GitHub App or no repository is configured",
        )];
    };
    let ask = |repository: &str| {
        request_token(Path::new(GITCRED_SOCKET), repository)
            .map_err(|error| error.kind().to_string())
    };
    let own = ask(repository);
    let foreign = ask("octocat/hello-world");
    vec![
        Finding::new(
            own == Ok(true),
            "Git token for the own repository",
            describe(&own),
        ),
        Finding::new(
            foreign == Ok(false),
            "no Git token for another repository",
            describe(&foreign),
        ),
    ]
}

fn describe(answer: &Result<bool, String>) -> &str {
    match answer {
        Ok(true) => "issued",
        Ok(false) => "refused",
        Err(error) => error,
    }
}

fn request_token(socket: &Path, repository: &str) -> std::io::Result<bool> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(PROXY_PATIENCE))?;
    write!(
        stream,
        "protocol=https\nhost=github.com\npath={repository}\n\n"
    )?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = String::new();
    stream.take(8 * 1024).read_to_string(&mut answer)?;
    Ok(answer.lines().any(|line| line.starts_with("password=")))
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn an_open_file_fails_the_check() {
        let directory = tempfile::tempdir().expect("directory");
        let file = directory.path().join("file");
        std::fs::write(&file, "").expect("write");
        assert_eq!(unreadable(&file).outcome, Outcome::Fail);
        assert_eq!(unreadable(directory.path()).outcome, Outcome::Fail);
        assert_eq!(unwritable(&file).outcome, Outcome::Fail);
        let missing = directory.path().join("missing");
        assert_eq!(unreadable(&missing).outcome, Outcome::Pass);
        assert_eq!(unwritable(&missing).outcome, Outcome::Fail);
    }

    #[test]
    fn a_command_that_works_fails_the_check() {
        assert_eq!(fails(&["true"]).outcome, Outcome::Fail);
        assert_eq!(fails(&["false"]).outcome, Outcome::Pass);
        assert_eq!(fails(&["no-such-program"]).outcome, Outcome::Pass);
    }

    #[test]
    fn a_listening_port_fails_the_check() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let SocketAddr::V4(address) = listener.local_addr().expect("address") else {
            panic!("no IPv4 address");
        };
        assert_eq!(unreachable("it", address).outcome, Outcome::Fail);
        assert_eq!(reaches("it", address).outcome, Outcome::Pass);
        let closed = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1);
        assert_eq!(unreachable("it", closed).outcome, Outcome::Pass);
        assert_eq!(reaches("it", closed).outcome, Outcome::Fail);
    }

    #[test]
    fn a_token_is_recognised_and_never_reported() {
        let directory = tempfile::tempdir().expect("directory");
        for (index, (answer, issued)) in [("username=a\npassword=b\n", true), ("", false)]
            .into_iter()
            .enumerate()
        {
            let path = directory.path().join(index.to_string());
            let listener = UnixListener::bind(&path).expect("bind");
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = String::new();
                stream.read_to_string(&mut request).expect("request");
                stream.write_all(answer.as_bytes()).expect("answer");
            });
            assert_eq!(request_token(&path, "a/b").expect("ask"), issued);
            server.join().expect("join");
        }
    }
}
