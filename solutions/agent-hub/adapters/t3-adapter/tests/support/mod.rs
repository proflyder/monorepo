#![allow(dead_code)]

pub mod guard;
pub mod t3;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::Duration;

use home_runtime::Supervisor;
use home_telemetry::TelemetryBuilder;
use t3_adapter::config::Common;
use tempfile::TempDir;
use tracing::level_filters::LevelFilter;
use tracing::subscriber::DefaultGuard;

pub const CANARY: &str = "canary-7f3a";
pub const PATIENCE: Duration = Duration::from_secs(20);

pub struct Bench {
    pub folder: TempDir,
    pub t3: t3::FakeT3,
    pub guard: guard::FakeGuard,
    pub supervisor: Supervisor,
    _logs: DefaultGuard,
}

impl Bench {
    pub async fn new() -> Self {
        let folder = tempfile::tempdir().expect("folder");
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

    pub fn common(&self) -> Common {
        let program = self.folder.path().join("t3");
        fs::write(&program, "#!/bin/sh\necho '{\"credential\":\"PAIRING\"}'\n").expect("program");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).expect("mode");
        Common {
            t3_origin: self.t3.origin.parse().expect("origin"),
            t3_program: program,
            t3_base_dir: None,
            guard_socket: self.folder.path().join("guard.sock"),
            guard_uid: rustix::process::geteuid().as_raw(),
            state_dir: self.state_dir(),
            metrics_addr: None,
        }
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
