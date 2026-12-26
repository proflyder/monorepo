#![allow(dead_code)]

pub mod guard;
pub mod t3;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use home_runtime::Supervisor;
use home_telemetry::TelemetryBuilder;
use hub_testing::{LocalListener, LocalStream, PrivateDirectory};
use t3_adapter::account::own_account;
use t3_adapter::auth::PairingSocket;
use t3_adapter::config::{Common, Server};
#[cfg(unix)]
use tokio::io::AsyncReadExt as _;
use tokio::io::AsyncWriteExt as _;
use tracing::level_filters::LevelFilter;
use tracing::subscriber::DefaultGuard;

pub const CANARY: &str = "canary-7f3a";
pub const PATIENCE: Duration = Duration::from_secs(20);

pub struct Bench {
    pub folder: PrivateDirectory,
    pub t3: t3::FakeT3,
    pub guard: guard::FakeGuard,
    pub supervisor: Supervisor,
    _logs: DefaultGuard,
}

impl Bench {
    pub async fn new() -> Self {
        let folder = PrivateDirectory::new();
        let logs = TelemetryBuilder::new()
            .with_max_level(LevelFilter::TRACE)
            .with_json()
            .with_file(folder.path().join("log"))
            .build()
            .expect("logs");
        let logs = tracing::subscriber::set_default(logs);
        Self {
            t3: t3::FakeT3::start().await,
            guard: guard::FakeGuard::bind(&folder.path().join("guard.sock")),
            supervisor: Supervisor::new(),
            folder,
            _logs: logs,
        }
    }

    pub fn server(&self) -> Server {
        Server {
            t3_origin: self.t3.origin.parse().expect("origin"),
            pairing_socket: self.folder.path().join("pairing.sock"),
        }
    }

    pub fn common(&self) -> Common {
        Common {
            server: self.server(),
            guard_socket: self.folder.path().join("guard.sock"),
            guard_uid: own_account().expect("account"),
            state_dir: self.state_dir(),
            metrics_addr: None,
        }
    }

    pub fn pairing(&self) -> PairingSocket {
        let path = self.folder.path().join("pairing.sock");
        let listener = LocalListener::private(&path).expect("pairing socket");
        tokio::spawn(async move {
            while let Ok(LocalStream { mut stream, .. }) = listener.accept().await {
                let answer = b"{\"credential\":\"PAIRING\"}\n";
                stream.write_all(answer).await.expect("answer");
                stream.shutdown().await.expect("end");
                #[cfg(unix)]
                assert_eq!(
                    stream.read(&mut [0; 1]).await.expect("close"),
                    0,
                    "the adapter sends nothing"
                );
            }
        });
        PairingSocket::new(path, own_account().expect("account"))
    }

    pub fn state_dir(&self) -> PathBuf {
        self.folder.path().join("state")
    }

    pub async fn stop(&self) {
        self.supervisor.shutdown(PATIENCE).await;
    }

    pub fn assert_nowhere(&self, secrets: &[&str]) {
        let mut files = vec![self.folder.path().join("log")];
        for entry in fs::read_dir(self.state_dir()).expect("state") {
            let path = entry.expect("entry").path();
            if path.file_name().is_some_and(|name| name != "token.json") {
                files.push(path);
            }
        }
        assert!(files.len() > 1);
        let log = fs::read_to_string(&files[0]).expect("log");
        assert!(log.contains("connected to the guard") && log.contains("\"TRACE\""));
        for path in files {
            let content = fs::read(&path).expect("content");
            for secret in secrets {
                let found = content
                    .windows(secret.len())
                    .any(|window| window == secret.as_bytes());
                assert!(!found, "{secret} is in {}", path.display());
            }
        }
    }
}
