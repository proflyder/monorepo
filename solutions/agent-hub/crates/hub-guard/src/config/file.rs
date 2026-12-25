use std::path::PathBuf;

use hub_identity::file::{Trusted, read_trusted};

use super::{ConfigError, NodeConfig};

const MAX_CONFIG_BYTES: u64 = 256 * 1024;

pub trait ConfigSource: Send + Sync + 'static {
    fn read(&self) -> Result<NodeConfig, ConfigError>;
}

#[derive(Clone, Debug)]
pub struct ConfigFile {
    pub path: PathBuf,
    pub owner: Trusted,
}

impl ConfigSource for ConfigFile {
    fn read(&self) -> Result<NodeConfig, ConfigError> {
        NodeConfig::parse(&read_trusted(&self.path, MAX_CONFIG_BYTES, self.owner)?)
    }
}
