pub mod archive;
pub mod components;
pub mod contents;
pub mod pack;
pub mod stage;
pub mod supply;

use serde::{Deserialize, Serialize};

use self::components::Component;
use crate::version::Version;

#[derive(Clone, Copy, Debug)]
pub struct Product {
    pub name: &'static str,
    pub programs: &'static [&'static str],
    pub server: &'static str,
    pub versions: &'static str,
    pub incoming: &'static str,
}

impl Product {
    #[must_use]
    pub fn file_name(&self, version: Version) -> String {
        format!("{}-{version}.tar.gz", self.name)
    }

    #[must_use]
    pub fn version_of(&self, file_name: &str) -> Option<Version> {
        file_name
            .strip_prefix(self.name)?
            .strip_prefix('-')?
            .strip_suffix(".tar.gz")?
            .parse()
            .ok()
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: Version,
    pub components: Vec<Component>,
}
