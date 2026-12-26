use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_hub_e2e::free_port;
use android_attestation::RevocationList;
use node_release::agent::Agent;
use node_release::bundle::stage::Source;
use node_release::root::Root;
use node_release::version::{Version, linked};
use node_testing::archive::archive;
use node_testing::workshop::{FakeProvenance, Workshop, signed};
use owner_node::config::{NodeConfig, Owner};
use owner_node::control::Background;
use owner_node::layout::{COMMAND, CURRENT, PRODUCT, REVOCATIONS};
use owner_node::lifecycle::{Lifecycle, UpdateOptions};
use owner_node::process::{Local, signal};
use owner_node::record::Record;
use rustix::process::Signal;
use tar::EntryType;

const LAB: &str = "OWNER_NODE_E2E_LAB";
const PATIENCE: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
const JOIN_PAUSE: Duration = Duration::from_millis(200);

fn profile(lab: &Path) -> String {
    let lab = lab.display();
    format!(
        r#"(version 1)
(allow default)
(deny file-write*)
(allow file-write*
  (subpath "{lab}/home/AgentHub") (subpath "{lab}/tmp")
  (literal "/dev/null") (literal "/dev/ptmx") (regex #"^/dev/tty"))
(allow process-exec (literal "/bin/ps") (with no-sandbox))
(deny network-outbound (remote ip))
(allow network-outbound (remote ip "localhost:*"))"#
    )
}

pub fn contained(test: &str, body: impl FnOnce(&Lab)) {
    if let Some(folder) = std::env::var_os(LAB) {
        body(&Lab::new(PathBuf::from(folder)));
        return;
    }
    let directory = tempfile::Builder::new()
        .prefix("hub")
        .tempdir_in("/private/tmp")
        .expect("lab");
    let lab = directory.path();
    for folder in ["home", "tmp", "agents"] {
        std::fs::create_dir(lab.join(folder)).expect("create");
    }
    std::fs::write(lab.join("home/.zprofile"), "profile").expect("write");
    let agent = lab.join("agents/claude");
    std::fs::copy(program("FAKE_T3_BIN"), &agent).expect("agent");
    executable(&agent);
    let before = tree(lab);
    let status = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &profile(lab)])
        .arg(std::env::current_exe().expect("test"))
        .args(["--exact", test, "--nocapture"])
        .env(LAB, lab)
        .env("HOME", lab.join("home"))
        .env("TMPDIR", lab.join("tmp"))
        .status()
        .expect("sandbox");
    let left = processes_after(lab, status.success());
    assert!(status.success(), "the contained test failed");
    assert!(left.is_empty(), "processes stay: {left:?}");
    assert_eq!(tree(lab), before, "files stay");
}

fn processes_after(lab: &Path, succeeded: bool) -> Vec<String> {
    if succeeded && eventually(|| processes(lab).is_empty()) {
        return Vec::new();
    }
    let left = processes(lab);
    for line in &left {
        let id = line.split_whitespace().next().map(str::parse);
        if let Some(Ok(id)) = id {
            signal(id, Signal::KILL);
        }
    }
    left
}

fn tree(folder: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).expect("list") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            found.extend(tree(&path));
            found.insert(path, None);
        } else {
            let content = std::fs::read(&path).expect("read");
            found.insert(path, Some(content));
        }
    }
    found
}

fn program(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable).unwrap_or_else(|| panic!("{variable} is not set"));
    std::path::absolute(path).expect("path")
}

fn executable(path: &Path) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

#[must_use]
pub fn processes(lab: &Path) -> Vec<String> {
    let output = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,stat=,command="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains(&format!("{}/", lab.display())))
        .map(str::to_owned)
        .collect()
}

pub fn eventually(mut reached: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while !reached() {
        if started.elapsed() > PATIENCE {
            return false;
        }
        std::thread::sleep(POLL);
    }
    true
}

pub struct Lab {
    pub folder: PathBuf,
    pub root: Root,
    port: u16,
}

pub struct Answer {
    pub succeeded: bool,
    pub text: String,
}

impl Answer {
    pub fn expect(self, part: &str) -> String {
        assert!(
            self.succeeded && self.text.contains(part),
            "no {part:?} in: {}",
            self.text
        );
        self.text
    }
}

impl Lab {
    fn new(folder: PathBuf) -> Self {
        for outside in ["outside", "home/outside", "agents/outside"] {
            assert!(
                std::fs::write(folder.join(outside), "").is_err(),
                "the sandbox does not hold"
            );
        }
        Self {
            root: Root::at(&folder.join("home/AgentHub")),
            folder,
            port: free_port(),
        }
    }

    #[must_use]
    pub fn config(&self, relay_address: SocketAddrV4, relay_key: String) -> NodeConfig {
        let agents = self.folder.join("agents");
        NodeConfig {
            node: "mac-a".to_owned(),
            owner: Owner {
                name: "owner".to_owned(),
                home: self.folder.join("home"),
            },
            agents: BTreeMap::from([(Agent::Claude, agents.join("claude"))]),
            path: vec![agents],
            t3_port: self.port,
            relay_address,
            relay_key,
            client_relay_address: "relay.example.com:7444".to_owned(),
            android_app: None,
        }
    }

    #[must_use]
    pub fn unreachable_relay() -> (SocketAddrV4, String) {
        (SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9), "ab".repeat(32))
    }

    fn node<T>(&self, action: impl FnOnce(&Lifecycle<'_>) -> T) -> T {
        action(&Lifecycle {
            root: &self.root,
            system: &Local,
            control: &Background(&self.root),
            join_pause: JOIN_PAUSE,
        })
    }

    #[must_use]
    pub fn version(&self) -> String {
        let current = linked(&self.root.path(CURRENT)).expect("link");
        current.expect("version").to_string()
    }

    fn with_release<T>(
        &self,
        version: &str,
        broken: bool,
        action: impl FnOnce(&Source<'_>, &Path) -> T,
    ) -> T {
        let mut workshop = Workshop::new(&PRODUCT);
        workshop.components.truncate(1);
        let t3 = std::fs::read(program("FAKE_T3_BIN")).expect("fake T3");
        let mut files = vec![
            ("t3-1", EntryType::Directory, &b""[..]),
            ("t3-1/t3", EntryType::Regular, &t3),
        ];
        if broken {
            files.push(("t3-1/broken", EntryType::Regular, b""));
        }
        workshop.replace(0, &archive(&files));
        for (name, variable) in [
            ("mac-node", "OWNER_NODE_BIN"),
            ("hub-guard", "HUB_GUARD_BIN"),
            ("t3-adapter", "T3_ADAPTER_BIN"),
        ] {
            let target = workshop.directory.path().join("programs").join(name);
            std::fs::copy(program(variable), target).expect("program");
        }
        let bundle = workshop.pack(version).expect("pack");
        let attestation = signed(&bundle);
        let source = Source {
            product: &PRODUCT,
            bundle: &bundle,
            attestation: &attestation,
        };
        action(&source, &workshop.downloads())
    }

    pub fn install(&self, version: &str, config: &NodeConfig) {
        self.with_release(version, false, |source, downloads| {
            self.node(|node| {
                let trust = FakeProvenance { accepts: true };
                node.install(config, source, downloads, &trust)
            })
        })
        .expect("install");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("time");
        let list = RevocationList::from_published(
            br#"{"entries":{"0ab1":{"status":"REVOKED"}}}"#,
            now.as_secs(),
        );
        let stored = list.expect("list").to_stored();
        std::fs::write(self.root.path(REVOCATIONS), stored).expect("write");
    }

    pub fn update(&self, version: &str, broken: bool, force: bool) -> anyhow::Result<Version> {
        self.with_release(version, broken, |source, downloads| {
            self.node(|node| {
                let options = UpdateOptions {
                    force,
                    ..UpdateOptions::default()
                };
                node.update(
                    source,
                    downloads,
                    &FakeProvenance { accepts: true },
                    options,
                )
            })
        })
    }

    #[must_use]
    pub fn command(&self) -> PathBuf {
        self.root.path(COMMAND)
    }

    pub fn hub(&self, arguments: &[&str]) -> Answer {
        self.hub_with(arguments, "")
    }

    pub fn hub_with(&self, arguments: &[&str], input: &str) -> Answer {
        let mut child = Command::new(self.command())
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("hub");
        let mut stdin = child.stdin.take().expect("stdin");
        let _not_read = stdin.write_all(input.as_bytes());
        drop(stdin);
        let output = child.wait_with_output().expect("output");
        let text = [output.stdout, output.stderr].concat();
        Answer {
            succeeded: output.status.success(),
            text: String::from_utf8(text).expect("text"),
        }
    }

    #[must_use]
    pub fn record(&self) -> Record {
        Record::load(&self.root).expect("record")
    }

    pub fn start_agent(&self) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).expect("T3");
        stream
            .write_all(b"GET /agent HTTP/1.1\r\n\r\n")
            .expect("request");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
        assert!(eventually(|| self.agents() == 1), "no agent");
    }

    #[must_use]
    pub fn agents(&self) -> usize {
        let agent = self.folder.join("agents/claude").display().to_string();
        let processes = processes(&self.folder);
        processes
            .iter()
            .filter(|line| line.contains(&agent))
            .count()
    }
}
