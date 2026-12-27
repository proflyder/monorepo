use std::time::Duration;

use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::Command;
use tokio::time::timeout;

use crate::config::NodeConfig;
use crate::launch::pairing_code;
use crate::layout::{CONFIG, PAIRING_SOCKET, TASKS_PAIRING_SOCKET};
use crate::process::wait;
use crate::system::channel::{Listener, connect};

const FOR_THE_ADAPTER: &[&str] = &[
    "--json",
    "--ttl",
    "2m",
    "--label",
    "hub-adapter",
    "--scope",
    "orchestration:read",
];
const FOR_ASSISTANTS: &[&str] = &[
    "--json",
    "--ttl",
    "2m",
    "--label",
    "hub-assistant",
    "--scope",
    "orchestration:read",
    "--scope",
    "orchestration:operate",
];
const FOR_THE_PHONE: &[&str] = &["--ttl", "10m", "--label", "phone"];
const ISSUE: Duration = Duration::from_secs(25);
const ANSWER: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug)]
pub enum Door {
    Signals,
    Tasks,
}

impl Door {
    const fn socket(self) -> &'static str {
        match self {
            Self::Signals => PAIRING_SOCKET,
            Self::Tasks => TASKS_PAIRING_SOCKET,
        }
    }

    const fn request(self) -> &'static [&'static str] {
        match self {
            Self::Signals => FOR_THE_ADAPTER,
            Self::Tasks => FOR_ASSISTANTS,
        }
    }
}

pub async fn serve(root: &Root, door: Door) -> anyhow::Result<()> {
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let listener =
        Listener::bind(&root.path(door.socket())).context("cannot open the pairing socket")?;
    loop {
        let mut stream = listener.accept().await?;
        match issue(root, &config, door).await {
            Ok(answer) => {
                let _caller_left = stream.write_all(&answer).await;
            }
            Err(error) => eprintln!("no pairing code: {error:#}"),
        }
    }
}

async fn issue(root: &Root, config: &NodeConfig, door: Door) -> anyhow::Result<Vec<u8>> {
    let launch = pairing_code(root, config, door.request())?;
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
    let status = pairing_code(root, &config, FOR_THE_PHONE)?
        .command()
        .status()
        .context("cannot start T3")?;
    Ok(status.success())
}

pub fn probe(root: &Root, door: Door) -> anyhow::Result<()> {
    let answer = wait(async {
        let stream = connect(&root.path(door.socket()))
            .await
            .context("cannot open the pairing socket")?;
        let mut answer = Vec::new();
        timeout(ANSWER, stream.take(LARGEST_ANSWER).read_to_end(&mut answer))
            .await
            .context("the pairing socket does not answer")??;
        Ok(answer)
    })?;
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
        let scopes = FOR_ASSISTANTS.iter().filter(|word| word.contains(':'));
        assert_eq!(scopes.count(), 2);
    }
}
