use std::path::Path;
use std::process::Command;

use anyhow::{Context, ensure};
use node_release::system::complete;
use serde::Deserialize;

use crate::layout::PRODUCT;
use crate::system::environment::neutral_folder;

const REGISTRY: &str = "https://ghcr.io";
const PACKAGES: &str = "ghcr.io/proflyder";
const ATTESTATIONS: &str = "https://api.github.com/repos/proflyder/monorepo/attestations";
const ONLY_HTTPS: [&str; 7] = [
    "--fail",
    "--location",
    "--proto",
    "=https",
    "--proto-redir",
    "=https",
    "--show-error",
];

pub trait Downloads {
    fn bundle(&self, sha256: &str, to: &Path) -> anyhow::Result<()>;
    fn attestation(&self, sha256: &str, to: &Path) -> anyhow::Result<()>;
    fn component(&self, url: &str, to: &Path) -> anyhow::Result<()>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Curl;

#[derive(Deserialize)]
struct Pass {
    token: String,
}

fn curl(url: &str) -> Command {
    let mut command = Command::new(neutral_folder().join("curl.exe"));
    command
        .args(ONLY_HTTPS)
        .args(["--connect-timeout", "15", "--retry", "3", url]);
    command
}

fn save(command: &mut Command, to: &Path) -> anyhow::Result<()> {
    let status = command
        .arg("--output")
        .arg(to)
        .status()
        .context("cannot start curl.exe of Windows")?;
    ensure!(status.success(), "the download failed: run this again");
    Ok(())
}

impl Downloads for Curl {
    fn bundle(&self, sha256: &str, to: &Path) -> anyhow::Result<()> {
        let packages = PACKAGES.trim_start_matches("ghcr.io/");
        let image = format!("{packages}/{}", PRODUCT.name);
        let pass = complete(
            curl(&format!(
                "{REGISTRY}/token?service=ghcr.io&scope=repository:{image}:pull"
            ))
            .arg("--silent"),
        )?;
        let pass: Pass = serde_json::from_str(&pass).context("the registry gave no pass")?;
        save(
            curl(&format!("{REGISTRY}/v2/{image}/blobs/sha256:{sha256}"))
                .arg("--progress-bar")
                .args(["--header", &format!("Authorization: Bearer {}", pass.token)]),
            to,
        )
    }

    fn attestation(&self, sha256: &str, to: &Path) -> anyhow::Result<()> {
        save(
            curl(&format!("{ATTESTATIONS}/sha256:{sha256}")).arg("--silent"),
            to,
        )
    }

    fn component(&self, url: &str, to: &Path) -> anyhow::Result<()> {
        save(curl(url).arg("--progress-bar"), to)
    }
}
