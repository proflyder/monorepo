use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use home_secret::Secret;
use serde::Deserialize;
use tokio::io::AsyncReadExt as _;
use tokio::process::Command;

use super::{Access, PairingCodes, SignInError};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_OUTPUT_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug)]
pub struct PairingCommand {
    program: PathBuf,
    base_dir: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Issued {
    credential: String,
}

impl PairingCommand {
    #[must_use]
    pub const fn new(program: PathBuf, base_dir: Option<PathBuf>) -> Self {
        Self { program, base_dir }
    }

    async fn output(&self, access: Access) -> std::io::Result<Vec<u8>> {
        let mut command = Command::new(&self.program);
        command.args(["auth", "pairing", "create", "--json", "--ttl", "2m"]);
        for scope in access.scopes() {
            command.args(["--scope", scope]);
        }
        if let Some(base_dir) = &self.base_dir {
            command.arg("--base-dir").arg(base_dir);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut output = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(MAX_OUTPUT_BYTES)
                .read_to_end(&mut output)
                .await?;
        }
        if !child.wait().await?.success() {
            return Err(std::io::Error::other("the pairing command failed"));
        }
        Ok(output)
    }
}

impl PairingCodes for PairingCommand {
    async fn code(&self, access: Access) -> Result<Secret, SignInError> {
        let output = tokio::time::timeout(TIMEOUT, self.output(access))
            .await
            .map_err(|_| SignInError::Pairing)?
            .map_err(|_| SignInError::Pairing)?;
        let issued: Issued = serde_json::from_slice(&output).map_err(|_| SignInError::Pairing)?;
        Ok(Secret::new(issued.credential))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::t3::Mode;

    fn script(folder: &tempfile::TempDir, body: &str) -> PairingCommand {
        let path = folder.path().join("t3");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        PairingCommand::new(path, Some(folder.path().to_owned()))
    }

    #[tokio::test]
    async fn the_command_asks_only_for_the_needed_scopes() {
        let folder = tempfile::tempdir().expect("folder");
        let command = script(
            &folder,
            "printf '%s ' \"$@\" > \"$(dirname \"$0\")/args\"; echo '{\"credential\":\"CODE\"}'",
        );
        let code = command.code(Access::ReadOnly).await.expect("code");
        assert_eq!(code.expose(), "CODE");
        let arguments = || fs::read_to_string(folder.path().join("args")).expect("arguments");
        assert!(arguments().contains("--scope orchestration:read "));
        assert!(!arguments().contains("operate"));
        command.code(Access::UpTo(Mode::Auto)).await.expect("code");
        assert!(arguments().contains("--scope orchestration:operate "));
    }

    #[tokio::test]
    async fn a_failed_or_chatty_command_gives_no_code() {
        let folder = tempfile::tempdir().expect("folder");
        for body in [
            "echo '{\"credential\":\"CODE\"}'; exit 1",
            "echo Token: CODE",
            "true",
        ] {
            let command = script(&folder, body);
            assert_eq!(
                command.code(Access::ReadOnly).await,
                Err(SignInError::Pairing),
                "{body}"
            );
        }
    }
}
