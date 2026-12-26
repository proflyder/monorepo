use std::fs::File;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use data_encoding::BASE64;
use hub_identity::signer::Signer as _;
use hub_protocol::key::KeyDigest;
use hub_testing::signer;
use hub_transport::join_token::JoinToken;
use p256::ecdsa::SigningKey;
use p256::pkcs8::EncodePrivateKey as _;
#[cfg(unix)]
use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

#[cfg(unix)]
use crate::usage::{self, Usage};
use crate::{PATIENCE, eventually, free_port, in_time};

pub const RELAY_SEED: u8 = 250;
const START_ATTEMPTS: usize = 3;

#[derive(Clone, Copy, Debug)]
pub struct Ports {
    pub nodes: SocketAddr,
    pub clients: SocketAddr,
    pub http: SocketAddr,
}

impl Ports {
    fn free() -> Self {
        let address = || (Ipv4Addr::LOCALHOST, free_port()).into();
        Self {
            nodes: address(),
            clients: address(),
            http: address(),
        }
    }
}

pub struct RelayProcess {
    pub ports: Ports,
    folder: TempDir,
    child: Option<Child>,
}

#[must_use]
pub fn relay_key() -> KeyDigest {
    signer(RELAY_SEED).public_key().digest()
}

fn program() -> PathBuf {
    let path = std::env::var_os("HUB_RELAY_BIN").expect("HUB_RELAY_BIN names the relay program");
    std::path::absolute(path).expect("path")
}

fn write_key(path: &Path) {
    let key = SigningKey::from_slice(&[RELAY_SEED; 32]).expect("key");
    let der = key.to_pkcs8_der().expect("encoding");
    let label = "PRIVATE KEY";
    let body = BASE64.encode(der.as_bytes());
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).expect("text"))
        .collect();
    let text = format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        lines.join("\n")
    );
    std::fs::write(path, text).expect("key file");
}

impl RelayProcess {
    pub async fn start() -> Self {
        let folder = tempfile::tempdir().expect("folder");
        write_key(&folder.path().join("key.pem"));
        let mut relay = Self {
            ports: Ports::free(),
            folder,
            child: None,
        };
        for _ in 0..START_ATTEMPTS {
            if relay.launch().await {
                return relay;
            }
            relay.ports = Ports::free();
        }
        panic!("the relay does not start: {}", relay.log());
    }

    pub async fn run_again(&mut self) {
        assert!(self.launch().await, "{}", self.log());
    }

    async fn launch(&mut self) -> bool {
        let log = File::options()
            .create(true)
            .append(true)
            .open(self.log_file())
            .expect("log");
        let child = Command::new(program())
            .arg("serve")
            .env("HUB_RELAY_KEY_FILE", self.folder.path().join("key.pem"))
            .env("HUB_RELAY_STATE", self.state_file())
            .env("HUB_RELAY_NODE_LISTEN", self.ports.nodes.to_string())
            .env("HUB_RELAY_CLIENT_LISTEN", self.ports.clients.to_string())
            .env("HUB_RELAY_HTTP_LISTEN", self.ports.http.to_string())
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("log"))
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .expect("relay");
        self.child = Some(child);
        let mut ready = false;
        eventually("the relay answers or ends", PATIENCE, async || {
            ready = self.http("/readyz").await.contains(" 200 ");
            ready || self.has_ended()
        })
        .await;
        ready
    }

    fn has_ended(&mut self) -> bool {
        let child = self.child.as_mut().expect("child");
        child.try_wait().expect("state").is_some()
    }

    fn log_file(&self) -> PathBuf {
        self.folder.path().join("relay.log")
    }

    fn state_file(&self) -> PathBuf {
        self.folder.path().join("relay.db")
    }

    #[must_use]
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.log_file()).expect("log")
    }

    #[must_use]
    pub fn stored(&self) -> Vec<u8> {
        let files = std::fs::read_dir(self.folder.path()).expect("folder");
        files
            .map(|file| file.expect("file").path())
            .filter(|path| path.file_name().is_some_and(|name| name != "key.pem"))
            .flat_map(|path| std::fs::read(path).expect("content"))
            .collect()
    }

    pub async fn token(&self) -> JoinToken {
        let output = Command::new(program())
            .args(["token", "create"])
            .env("HUB_RELAY_STATE", self.state_file())
            .output()
            .await
            .expect("token command");
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).expect("text");
        JoinToken::parse(text.trim()).expect("token")
    }

    pub async fn http(&self, path: &str) -> String {
        let mut answer = Vec::new();
        let exchange = async {
            let mut stream = TcpStream::connect(self.ports.http).await?;
            let request =
                format!("GET {path} HTTP/1.1\r\nhost: relay\r\nconnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await?;
            stream.read_to_end(&mut answer).await
        };
        let _refused = in_time("an HTTP answer", exchange).await;
        String::from_utf8(answer).expect("text")
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        let child = self.child.as_ref().and_then(Child::id);
        child.expect("a running relay")
    }

    pub async fn kill(&mut self) {
        let mut child = self.child.take().expect("a running relay");
        child.kill().await.expect("killed");
    }
}

#[cfg(unix)]
impl RelayProcess {
    #[must_use]
    pub fn usage(&self) -> Usage {
        usage::of(self.id())
    }

    fn signal(&self, signal: Signal) {
        let id = i32::try_from(self.id()).ok().and_then(Pid::from_raw);
        kill_process(id.expect("process"), signal).expect("signal");
    }

    pub fn freeze(&self) {
        self.signal(Signal::STOP);
    }

    pub fn thaw(&self) {
        self.signal(Signal::CONT);
    }

    pub async fn stop(&mut self) {
        self.signal(Signal::TERM);
        let mut child = self.child.take().expect("a running relay");
        let status = in_time("the relay ends", child.wait()).await;
        assert!(status.expect("status").success(), "{}", self.log());
    }
}
