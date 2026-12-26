use std::fs::Permissions;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use node_release::system::remove_if_present;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixListener;
use tokio::process::Command;
use tokio::time::timeout;

use crate::config::NodeConfig;
use crate::launch::pairing_code;
use crate::layout::{CONFIG, PAIRING_SOCKET};

const FOR_THE_ADAPTER: &[&str] = &[
    "--json",
    "--ttl",
    "2m",
    "--label",
    "hub-adapter",
    "--scope",
    "orchestration:read",
];
const FOR_THE_PHONE: &[&str] = &["--ttl", "10m", "--label", "phone"];
const ISSUE: Duration = Duration::from_secs(25);
const ANSWER: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: u64 = 64 * 1024;

pub async fn serve(root: &Root) -> anyhow::Result<()> {
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let path = root.path(PAIRING_SOCKET);
    remove_if_present(&path)?;
    let listener = UnixListener::bind(&path).context("cannot open the pairing socket")?;
    std::fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    loop {
        let (mut stream, _) = listener.accept().await?;
        match issue(root, &config).await {
            Ok(answer) => {
                let _caller_left = stream.write_all(&answer).await;
            }
            Err(error) => eprintln!("no pairing code: {error:#}"),
        }
    }
}

async fn issue(root: &Root, config: &NodeConfig) -> anyhow::Result<Vec<u8>> {
    let launch = pairing_code(root, config, FOR_THE_ADAPTER);
    let mut command = Command::from(launch.command());
    let output = timeout(ISSUE, command.kill_on_drop(true).output())
        .await
        .context("T3 did not answer in time")??;
    if !output.status.success() {
        bail!(
            "T3 failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

pub fn show(root: &Root) -> anyhow::Result<bool> {
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let status = pairing_code(root, &config, FOR_THE_PHONE)
        .command()
        .status()
        .context("cannot start T3")?;
    Ok(status.success())
}

pub fn probe(root: &Root) -> anyhow::Result<()> {
    let stream =
        UnixStream::connect(root.path(PAIRING_SOCKET)).context("cannot open the pairing socket")?;
    stream.set_read_timeout(Some(ANSWER))?;
    let mut answer = Vec::new();
    stream
        .take(LARGEST_ANSWER)
        .read_to_end(&mut answer)
        .context("the pairing socket does not answer")?;
    let answer: serde_json::Value =
        serde_json::from_slice(&answer).context("no code came: read logs/pairing.log")?;
    ensure!(answer["credential"].is_string(), "the answer has no code");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_for_the_adapter_can_only_read() {
        assert!(FOR_THE_ADAPTER.ends_with(&["orchestration:read"]));
        assert!(!FOR_THE_ADAPTER.concat().contains("operate"));
    }
}
