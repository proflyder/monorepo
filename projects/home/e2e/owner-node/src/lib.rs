use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_hub_e2e::relay::{RelayProcess, relay_key};
use android_attestation::RevocationList;
use node_release::agent::Agent;
use node_release::bundle::stage::Source;
use node_release::root::Root;
use node_release::version::{Version, linked};
use node_testing::workshop::{FakeProvenance, Workshop, signed};
use owner_node::config::{NodeConfig, Owner};
use owner_node::layout::{COMMAND, CURRENT, PRODUCT, REVOCATIONS, T3_DATA, T3_PROGRAM};
use owner_node::lifecycle::{Lifecycle, UpdateOptions};
use owner_node::process::Local;
use owner_node::record::Record;

#[cfg(unix)]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use mac as machine;
#[cfg(windows)]
use windows as machine;

#[cfg(unix)]
pub use mac::{FakeLaunchd, contained_without_accounts};
pub use machine::{contained, end, processes};

const PATIENCE: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
const JOIN_PAUSE: Duration = Duration::from_millis(200);

pub(crate) fn tree(folder: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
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

#[must_use]
pub fn program(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable).unwrap_or_else(|| panic!("{variable} is not set"));
    std::path::absolute(path).expect("path")
}

fn free_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
    listener.local_addr().expect("address").port()
}

pub(crate) fn prepare(lab: &Path) {
    for folder in ["home", "tmp", "agents"] {
        std::fs::create_dir(lab.join(folder)).expect("create");
    }
    std::fs::copy(
        program("FAKE_T3_BIN"),
        lab.join("agents").join(machine::AGENT),
    )
    .expect("agent");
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

#[derive(Debug)]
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
            node: "node-a".to_owned(),
            owner: Owner {
                name: "owner".to_owned(),
                home: self.folder.join("home"),
            },
            agents: BTreeMap::from([(Agent::Claude, agents.join(machine::AGENT))]),
            path: vec![agents],
            t3_port: self.port,
            relay_address,
            relay_key,
            client_relay_address: "relay.example.com:7444".to_owned(),
            android_app: None,
        }
    }

    #[must_use]
    pub fn config_for(&self, relay: &RelayProcess) -> NodeConfig {
        let SocketAddr::V4(address) = relay.ports.nodes else {
            panic!("no IPv4 address");
        };
        self.config(address, hex::encode(relay_key().as_bytes()))
    }

    #[must_use]
    pub fn unreachable_relay() -> (SocketAddrV4, String) {
        (SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9), "ab".repeat(32))
    }

    fn node<T>(&self, action: impl FnOnce(&Lifecycle<'_>) -> T) -> T {
        action(&Lifecycle {
            root: &self.root,
            system: &Local,
            control: &machine::control(self),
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
        let server = Path::new(T3_PROGRAM).file_name().expect("name");
        let server = format!("t3-1/{}", server.display());
        let mut files = vec![(server.as_str(), t3.as_slice())];
        if broken {
            files.push(("t3-1/broken", b""));
        }
        workshop.replace(0, &machine::packed(&files));
        for (name, variable) in PRODUCT.programs.iter().zip([
            "OWNER_NODE_BIN",
            "HUB_GUARD_BIN",
            "T3_ADAPTER_BIN",
            "NODE_LAUNCHER_BIN",
        ]) {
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
            .envs(machine::variables(&self.folder))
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
        let _started = self.ask_t3("/agent");
        assert!(eventually(|| self.agents() == 1), "no agent");
    }

    #[must_use]
    pub fn ask_t3(&self, path: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).expect("T3");
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes())
            .expect("request");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
        answer
    }

    #[must_use]
    pub fn calls(&self, tool: &str) -> usize {
        let calls = std::fs::read_to_string(self.root.path(T3_DATA).join("calls"));
        let calls = calls.unwrap_or_default();
        calls.lines().filter(|line| line.starts_with(tool)).count()
    }

    #[must_use]
    pub fn agents(&self) -> usize {
        let agent = self
            .folder
            .join("agents")
            .join(machine::AGENT)
            .display()
            .to_string();
        let processes = processes(&self.folder);
        processes
            .iter()
            .filter(|line| line.contains(&agent))
            .count()
    }
}
