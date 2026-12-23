use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;

const PIDOF: &str = "/bin/pidof";
const AGENT: &str = "/usr/bin/bt-agent";
const DEADLINE: Duration = Duration::from_secs(3);

pub async fn ensure_running() -> io::Result<()> {
    ensure(Path::new(PIDOF), Path::new(AGENT)).await
}

async fn ensure(pidof: &Path, agent: &Path) -> io::Result<()> {
    let name = agent.file_name().unwrap_or_default();
    if run(Command::new(pidof).arg(name)).await?.success() {
        return Ok(());
    }
    let status = run(Command::new(agent).args(["-c", "NoInputNoOutput", "-d"])).await?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("bt-agent: {status}")))
    }
}

async fn run(command: &mut Command) -> io::Result<ExitStatus> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    timeout(DEADLINE, child).await?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::PathBuf;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn the_agent_starts_only_when_none_is_running() {
        let dir = std::env::temp_dir().join(format!("pulsar-bt-agent-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("started");
        let agent = script(
            &dir,
            "bt-agent",
            &format!("echo \"$@\" >> '{}'", log.display()),
        );
        let running = script(&dir, "running", "[ \"$1\" = bt-agent ]");
        let absent = script(&dir, "absent", "exit 1");

        ensure(&running, &agent).await.unwrap();
        assert!(!log.exists());
        ensure(&absent, &agent).await.unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "-c NoInputNoOutput -d\n");
        assert!(ensure(&absent, &dir.join("missing")).await.is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
