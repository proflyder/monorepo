use std::fs::{DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::{System, replace_file};

use crate::config::MacConfig;
use crate::environment::{self, Variables};
use crate::host::{Mac, clean};
use crate::layout::{
    ADAPTER_PROGRAM, ADAPTER_STATE, ADAPTERS, CONFIG, CONTROL_SOCKET, GUARD_CONFIG, GUARD_LOGS,
    GUARD_PROGRAM, GUARD_STATE, OWNER_LOGS, REVOCATIONS, T3_DATA, T3_PROGRAM, T3_SETTINGS,
};
use crate::services::Service;
use crate::settings;

const PRIVATE_DIRECTORY: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;
const LARGEST_LOG: u64 = 10 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: &'static str,
    pub arguments: Vec<String>,
    pub variables: Variables,
    pub folder: String,
    pub logs: &'static str,
}

#[must_use]
pub fn launch(service: Service, config: &MacConfig, guard: u32, temporary: &str) -> Option<Launch> {
    let launch = |program, arguments: &[&str], variables, logs| Launch {
        program,
        arguments: arguments.iter().map(|&part| part.to_owned()).collect(),
        variables,
        folder: "/".to_owned(),
        logs,
    };
    match service {
        Service::Guard => Some(launch(
            GUARD_PROGRAM,
            &[
                "serve",
                "--config",
                GUARD_CONFIG,
                "--state-dir",
                GUARD_STATE,
                "--control-socket",
                CONTROL_SOCKET,
                "--adapters-dir",
                ADAPTERS,
                "--revocations",
                REVOCATIONS,
            ],
            Variables::new(),
            GUARD_LOGS,
        )),
        Service::T3 => Some(Launch {
            folder: config.owner.home.display().to_string(),
            ..launch(
                T3_PROGRAM,
                &[
                    "serve",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &config.t3_port.to_string(),
                    "--no-browser",
                ],
                environment::t3(config, temporary),
                OWNER_LOGS,
            )
        }),
        Service::Pairing => Some(launch(
            T3_PROGRAM,
            &[
                "auth",
                "pairing",
                "create",
                "--json",
                "--ttl",
                "2m",
                "--label",
                "hub-adapter",
                "--scope",
                "orchestration:read",
            ],
            environment::pairing(config, temporary),
            OWNER_LOGS,
        )),
        Service::Adapter => Some(launch(
            ADAPTER_PROGRAM,
            &["signals"],
            environment::adapter(config, guard),
            OWNER_LOGS,
        )),
        Service::Revocations => None,
    }
}

pub fn become_service(service: Service) -> anyhow::Result<()> {
    let root = Root::system();
    let config = MacConfig::load(&root.path(CONFIG))?;
    let guard = root
        .path(GUARD_STATE)
        .symlink_metadata()
        .context("the guard has no state")?
        .uid();
    let user = rustix::process::geteuid().as_raw();
    let expected = if service == Service::Guard {
        guard
    } else {
        config.owner.uid
    };
    if user != expected && service.in_session() {
        return Ok(());
    }
    ensure!(user == expected, "{} runs as another user", service.name());
    let temporary = Mac.run("/usr/bin/getconf", &["DARWIN_USER_TEMP_DIR"])?;
    let launch = launch(service, &config, guard, temporary.trim())
        .context("this service has no program of its own")?;
    prepare(&root, service, &config)?;
    let log = open_log(&root.path(launch.logs), service.name())?;
    let arguments: Vec<_> = launch.arguments.iter().map(String::as_str).collect();
    let mut command = clean(launch.program, &arguments);
    command
        .envs(launch.variables)
        .current_dir(launch.folder)
        .stdin(Stdio::null())
        .stderr(log.try_clone()?);
    if service != Service::Pairing {
        command.stdout(log);
    }
    Err(command.exec()).with_context(|| format!("cannot start {}", launch.program))
}

fn prepare(root: &Root, service: Service, config: &MacConfig) -> anyhow::Result<()> {
    match service {
        Service::T3 => {
            private_directory(&root.path(T3_DATA))?;
            write_settings(&root.path(T3_SETTINGS), config)
        }
        Service::Adapter => private_directory(&root.path(ADAPTER_STATE)),
        Service::Guard | Service::Pairing | Service::Revocations => Ok(()),
    }
}

fn write_settings(path: &Path, config: &MacConfig) -> anyhow::Result<()> {
    let existing = match std::fs::read(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("cannot read the T3 settings"),
    };
    let text = settings::merged(existing.as_deref(), config)?;
    replace_file(path, text.as_bytes(), PRIVATE_FILE, |_| Ok(()))
        .context("cannot write the T3 settings")
}

pub fn private_directory(path: &Path) -> anyhow::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(PRIVATE_DIRECTORY)
        .create(path)
        .with_context(|| format!("cannot create {}", path.display()))
}

fn open_log(folder: &Path, name: &str) -> anyhow::Result<File> {
    private_directory(folder)?;
    let path = folder.join(format!("{name}.log"));
    if path.metadata().is_ok_and(|log| log.len() > LARGEST_LOG) {
        std::fs::rename(&path, folder.join(format!("{name}.old.log")))?;
    }
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(PRIVATE_FILE)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;

    #[test]
    fn t3_listens_on_loopback_only_and_starts_in_the_home_folder() {
        let launch = launch(Service::T3, &example(), 450, "/tmp").expect("launch");
        let arguments = launch.arguments.join(" ");
        assert_eq!(arguments, "serve --host 127.0.0.1 --port 3783 --no-browser");
        assert_eq!(launch.folder, "/Users/owner");
    }

    #[test]
    fn a_pairing_code_can_only_read() {
        let launch = launch(Service::Pairing, &example(), 450, "/tmp").expect("launch");
        assert!(
            launch
                .arguments
                .ends_with(&["orchestration:read".to_owned()])
        );
        assert!(!launch.arguments.join(" ").contains("operate"));
    }

    #[test]
    fn a_large_log_is_put_aside_once() {
        let directory = tempfile::tempdir().expect("directory");
        let folder = directory.path().join("log");
        let log = open_log(&folder, "t3").expect("open");
        assert_eq!(log.metadata().expect("metadata").mode() & 0o777, 0o600);
        log.set_len(LARGEST_LOG + 1).expect("grow");
        let log = open_log(&folder, "t3").expect("again");
        assert_eq!(log.metadata().expect("metadata").len(), 0);
        assert_eq!(std::fs::read_dir(&folder).expect("list").count(), 2);
    }
}
