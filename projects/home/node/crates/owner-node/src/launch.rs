use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context;
use node_release::root::Root;
use node_release::system::replace_file;
use serde::{Deserialize, Serialize};

use crate::assistant::targets::ensure_present;
use crate::config::NodeConfig;
use crate::environment::{self, Variables, neutral_folder};
use crate::layout::{
    ADAPTER_PROGRAM, ADAPTER_STATE, ADAPTERS, CONTROL_SOCKET, GUARD_CONFIG, GUARD_PROGRAM,
    GUARD_STATE, LOGS, PROGRAM, REVOCATIONS, T3_DATA, T3_PROGRAM, T3_SETTINGS, TASKS_STATE,
    installed,
};
use crate::process::clean;
use crate::settings;
use crate::system::files::{create_directories, private};

const PRIVATE_FILE: u32 = 0o600;
const LARGEST_LOG: u64 = 10 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Guard,
    T3,
    Pairing,
    Adapter,
    Revocations,
    TasksPairing,
    Tasks,
    Backup,
}

impl Part {
    pub const ASSISTANT: [Self; 2] = [Self::TasksPairing, Self::Tasks];

    pub const BACKUP: [Self; 1] = [Self::Backup];

    pub const ALWAYS: [Self; 5] = [
        Self::Guard,
        Self::T3,
        Self::Pairing,
        Self::Adapter,
        Self::Revocations,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Guard => "guard",
            Self::T3 => "t3",
            Self::Pairing => "pairing",
            Self::Adapter => "adapter",
            Self::Revocations => "revocations",
            Self::TasksPairing => "tasks-pairing",
            Self::Tasks => "tasks",
            Self::Backup => "backup",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub variables: Variables,
    pub folder: PathBuf,
}

impl Launch {
    #[must_use]
    pub fn command(&self) -> Command {
        let arguments: Vec<_> = self.arguments.iter().map(String::as_str).collect();
        let mut command = clean(&self.program, &arguments);
        command
            .envs(self.variables.iter().map(|(name, value)| (*name, value)))
            .current_dir(&self.folder)
            .stdin(Stdio::null());
        command
    }
}

#[must_use]
pub fn text(root: &Root, path: &str) -> String {
    root.path(path).display().to_string()
}

pub fn own_program(root: &Root, action: &str) -> anyhow::Result<Launch> {
    Ok(Launch {
        program: installed(root, PROGRAM)?,
        arguments: vec![
            "--folder".to_owned(),
            root.base().display().to_string(),
            action.to_owned(),
        ],
        variables: Variables::new(),
        folder: neutral_folder(),
    })
}

pub fn launch(part: Part, root: &Root, config: &NodeConfig) -> anyhow::Result<Launch> {
    let path = |path: &str| text(root, path);
    Ok(match part {
        Part::Guard => Launch {
            program: installed(root, GUARD_PROGRAM)?,
            arguments: [
                "serve",
                "--as-owner",
                "--config",
                &path(GUARD_CONFIG),
                "--state-dir",
                &path(GUARD_STATE),
                "--control-socket",
                &path(CONTROL_SOCKET),
                "--adapters-dir",
                &path(ADAPTERS),
                "--revocations",
                &path(REVOCATIONS),
            ]
            .map(str::to_owned)
            .to_vec(),
            variables: Variables::new(),
            folder: neutral_folder(),
        },
        Part::T3 => Launch {
            program: installed(root, T3_PROGRAM)?,
            arguments: [
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                &config.t3_port.to_string(),
                "--no-browser",
            ]
            .map(str::to_owned)
            .to_vec(),
            variables: environment::t3(root, config),
            folder: config.owner.home.clone(),
        },
        Part::Adapter => Launch {
            program: installed(root, ADAPTER_PROGRAM)?,
            arguments: vec!["signals".to_owned(), "--as-owner".to_owned()],
            variables: environment::signals(root, config)?,
            folder: neutral_folder(),
        },
        Part::Tasks => Launch {
            program: installed(root, ADAPTER_PROGRAM)?,
            arguments: vec!["tasks".to_owned(), "--as-owner".to_owned()],
            variables: environment::tasks(root, config)?,
            folder: neutral_folder(),
        },
        Part::Pairing => own_program(root, "serve-pairing")?,
        Part::TasksPairing => own_program(root, "serve-tasks-pairing")?,
        Part::Revocations => own_program(root, "keep-revocations")?,
        Part::Backup => own_program(root, "keep-backup")?,
    })
}

pub fn pairing_code(
    root: &Root,
    config: &NodeConfig,
    arguments: &[&str],
) -> anyhow::Result<Launch> {
    Ok(Launch {
        program: installed(root, T3_PROGRAM)?,
        arguments: ["auth", "pairing", "create"]
            .iter()
            .chain(arguments)
            .map(|&part| part.to_owned())
            .collect(),
        variables: environment::pairing(root, config),
        folder: neutral_folder(),
    })
}

pub fn prepare(part: Part, root: &Root, config: &NodeConfig) -> anyhow::Result<()> {
    match part {
        Part::T3 => {
            private_directory(&root.path(T3_DATA))?;
            write_settings(&root.path(T3_SETTINGS), config)
        }
        Part::Adapter => private_directory(&root.path(ADAPTER_STATE)),
        Part::Tasks => {
            private_directory(&root.path(TASKS_STATE))?;
            ensure_present(root)
        }
        Part::Guard | Part::Pairing | Part::TasksPairing | Part::Revocations | Part::Backup => {
            Ok(())
        }
    }
}

fn write_settings(path: &Path, config: &NodeConfig) -> anyhow::Result<()> {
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
    create_directories(path).with_context(|| format!("cannot create {}", path.display()))
}

pub fn open_log(root: &Root, name: &str) -> anyhow::Result<File> {
    let folder = root.path(LOGS);
    private_directory(&folder)?;
    let path = folder.join(format!("{name}.log"));
    if path.metadata().is_ok_and(|log| log.len() > LARGEST_LOG) {
        std::fs::rename(&path, folder.join(format!("{name}.old.log")))?;
    }
    private()
        .append(true)
        .create(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use node_release::version::point_to;

    use super::*;
    use crate::config::tests::example;
    use crate::layout::CURRENT;

    pub fn installed_root() -> (tempfile::TempDir, Root) {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        let version = "0.1.0".parse().expect("version");
        point_to(&root.path(CURRENT), version).expect("point");
        (directory, root)
    }

    #[test]
    fn t3_listens_on_loopback_only_and_starts_in_the_home_folder() {
        let (_directory, root) = installed_root();
        let launch = launch(Part::T3, &root, &example()).expect("launch");
        assert_eq!(
            launch.arguments.join(" "),
            "serve --host 127.0.0.1 --port 3783 --no-browser"
        );
        assert_eq!(launch.folder, example().owner.home);
    }

    #[test]
    fn every_program_and_every_path_is_in_the_own_folder() {
        let (_directory, root) = installed_root();
        for part in [&Part::ALWAYS[..], &Part::ASSISTANT, &Part::BACKUP].concat() {
            let launch = launch(part, &root, &example()).expect("launch");
            assert!(launch.program.starts_with(root.base()));
            for argument in launch.arguments.iter().map(Path::new) {
                assert!(
                    !argument.is_absolute() || argument.starts_with(root.base()),
                    "{}",
                    argument.display()
                );
            }
        }
    }

    #[test]
    fn a_large_log_is_put_aside_once() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        let log = open_log(&root, "t3").expect("open");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            assert_eq!(log.metadata().expect("metadata").mode() & 0o777, 0o600);
        }
        drop(log);
        File::options()
            .write(true)
            .open(root.path(LOGS).join("t3.log"))
            .and_then(|log| log.set_len(LARGEST_LOG + 1))
            .expect("grow");
        let log = open_log(&root, "t3").expect("again");
        assert_eq!(log.metadata().expect("metadata").len(), 0);
        assert_eq!(std::fs::read_dir(root.path(LOGS)).expect("list").count(), 2);
    }
}
