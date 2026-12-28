use std::path::PathBuf;

use node_release::bundle::Product;
use node_release::root::Root;

use crate::layout::{CURRENT, SUPERVISOR_LOCK};
use crate::product;

pub const MACHINE: &str = "Mac";
pub const NAME: &str = "mac-node";
pub const COMMAND: &str = "/hub";
pub const PROGRAM: &str = "bin/mac-node";
pub const GUARD_PROGRAM: &str = "bin/hub-guard";
pub const ADAPTER_PROGRAM: &str = "bin/t3-adapter";
pub const T3_PROGRAM: &str = PRODUCT.server;
pub const SUPERVISOR_PROCESS: &str = SUPERVISOR_LOCK;
pub const SHELL_DIRECTORY: &str = "/shell";
pub const SHELL: &str = "/shell/zsh";
pub const LAUNCHER: &str = "/Agent Hub";
pub const LAUNCHER_PROGRAM: &str = "bin/node-launcher";
pub const LABEL: &str = "dev.proflyder.home.agent-hub";
pub const T3_POLICY: &str = "/Library/Application Support/T3Code/policy.json";

pub const PRODUCT: Product = product::MAC;

pub fn installed(root: &Root, program: &str) -> anyhow::Result<PathBuf> {
    Ok(root.path(CURRENT).join(program))
}
