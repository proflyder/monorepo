pub mod archive;
pub mod components;
pub mod contents;
pub mod pack;
pub mod stage;
pub mod supply;

use serde::{Deserialize, Serialize};

use self::components::Component;
use crate::version::Version;

pub const PROGRAMS: &[&str] = &[
    "node-admin",
    "node-egress",
    "node-gitcred",
    "hub-guard",
    "t3-adapter",
];

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: Version,
    pub components: Vec<Component>,
}

#[must_use]
pub fn file_name(version: Version) -> String {
    format!("node-bundle-{version}.tar.gz")
}

#[must_use]
pub fn version_of(file_name: &str) -> Option<Version> {
    file_name
        .strip_prefix("node-bundle-")?
        .strip_suffix(".tar.gz")?
        .parse()
        .ok()
}
