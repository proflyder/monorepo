use std::path::PathBuf;

use anyhow::Context as _;
use node_release::bundle::Product;
use node_release::root::Root;
use node_release::version::linked;

use crate::layout::{CURRENT, VERSIONS};
use crate::product;

pub const MACHINE: &str = "PC";
pub const NAME: &str = "owner-node";
pub const COMMAND: &str = "/hub.cmd";
pub const PROGRAM: &str = "bin/owner-node.exe";
pub const GUARD_PROGRAM: &str = "bin/hub-guard.exe";
pub const ADAPTER_PROGRAM: &str = "bin/t3-adapter.exe";
pub const T3_PROGRAM: &str = PRODUCT.server;
pub const SUPERVISOR_PROCESS: &str = "/state/supervisor.pid";
pub const SUPERVISOR_CHANNEL: &str = "/run/supervisor.sock";
pub const T3_POLICY: &str = r"C:\Program Files\T3Code\policy.json";

pub const EXIT_KEPT_BY_TERMINAL: u8 = 76;
pub const EXIT_REMOVED: u8 = 77;

pub const PRODUCT: Product = product::WINDOWS;

pub fn installed(root: &Root, program: &str) -> anyhow::Result<PathBuf> {
    let version = linked(&root.path(CURRENT))?.context("nothing is installed")?;
    Ok(root.path(&format!("{VERSIONS}/{version}/{program}")))
}
