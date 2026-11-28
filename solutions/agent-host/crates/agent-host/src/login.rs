use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use serde::Serialize;

use crate::config::InstanceConfig;
use crate::process;
use crate::runner::RunnerError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStatus {
    Ok,
    Required,
    Unknown,
}

pub struct LoginState {
    file: Option<PathBuf>,
    failed_at: Mutex<Option<SystemTime>>,
}

impl LoginState {
    #[must_use]
    pub fn new(config: &InstanceConfig) -> Self {
        Self::with_file(config.login().map(|login| login.credentials_file.clone()))
    }

    #[must_use]
    pub const fn with_file(file: Option<PathBuf>) -> Self {
        Self {
            file,
            failed_at: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn status(&self) -> LoginStatus {
        let Some(file) = &self.file else {
            return LoginStatus::Unknown;
        };
        let Ok(modified) = std::fs::metadata(file).and_then(|meta| meta.modified()) else {
            return LoginStatus::Required;
        };
        let failed_at = *self
            .failed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match failed_at {
            Some(failed) if modified <= failed => LoginStatus::Required,
            _ => LoginStatus::Ok,
        }
    }

    pub fn auth_failed(&self) {
        *self
            .failed_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(SystemTime::now());
    }
}

pub fn command(config: &InstanceConfig) -> Result<tokio::process::Command, RunnerError> {
    let (Some(login), Some(process_config)) = (config.login(), config.process()) else {
        return Err(RunnerError::Config(
            "this instance has no login block".into(),
        ));
    };
    crate::isolation::prepare(config)?;
    let vars: BTreeMap<&str, String> = [
        ("instance", config.instance.clone()),
        ("state_dir", config.state_dir.to_string_lossy().into_owned()),
    ]
    .into_iter()
    .collect();
    let args = process::expand(&login.args, &vars);
    Ok(process::interactive_command(
        process_config,
        &args,
        &config.state_dir,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn config(credentials: &Path, state: &Path) -> InstanceConfig {
        let text = format!(
            "
instance: work
state_dir: {state}
persona_file: persona.md
channels:
  chat: {{}}
runner:
  kind: cli-stream
  args:
    base: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  guarantees:
    config_dir_env: CLI_CONFIG
    arg_groups: [[\"--deny\"], [\"--builtin\", \"{{builtin_tools}}\"]]
  login:
    args: [[\"login\"]]
    credentials_file: {credentials}
  process:
    program: /bin/cli
    env:
      HOME: {state}/home
      CLI_CONFIG: {state}/cli
",
            state = state.display(),
            credentials = credentials.display(),
        );
        InstanceConfig::parse(&text, Path::new("/")).unwrap()
    }

    #[test]
    fn status_follows_the_credentials_file_and_auth_failures() {
        let dir = tempfile::tempdir().unwrap();
        let credentials = dir.path().join("cli/creds.json");
        let state = LoginState::new(&config(&credentials, dir.path()));
        assert_eq!(state.status(), LoginStatus::Required);
        std::fs::create_dir_all(credentials.parent().unwrap()).unwrap();
        std::fs::write(&credentials, "{}").unwrap();
        assert_eq!(state.status(), LoginStatus::Ok);
        state.auth_failed();
        assert_eq!(state.status(), LoginStatus::Required);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&credentials, "{\"new\":true}").unwrap();
        assert_eq!(state.status(), LoginStatus::Ok);
    }

    #[test]
    fn credentials_must_live_in_the_cli_configuration_directory() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("home/creds.json");
        let text = std::panic::catch_unwind(|| config(&outside, dir.path()));
        assert!(text.is_err());
    }
}
