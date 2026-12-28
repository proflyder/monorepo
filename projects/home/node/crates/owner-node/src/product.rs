use node_release::bundle::Product;
use node_release::bundle::components::Platform;

use crate::layout::{INCOMING, VERSIONS};

pub const MAC: Product = Product {
    name: "mac-node-bundle",
    programs: &["mac-node", "hub-guard", "t3-adapter", "node-launcher"],
    server: "t3/t3",
    versions: VERSIONS,
    incoming: INCOMING,
};

pub const WINDOWS: Product = Product {
    name: "windows-node-bundle",
    programs: &["owner-node.exe", "hub-guard.exe", "t3-adapter.exe"],
    server: "t3/t3.exe",
    versions: VERSIONS,
    incoming: INCOMING,
};

pub fn product_for(platform: Platform) -> anyhow::Result<&'static Product> {
    match platform {
        Platform::DarwinArm64 => Ok(&MAC),
        Platform::Win32X64 => Ok(&WINDOWS),
        Platform::LinuxX64 => anyhow::bail!("this node does not run on Linux"),
    }
}
