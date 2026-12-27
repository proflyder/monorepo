use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_connector::channels::{Channels, Endpoint, TcpDialers};
use hub_connector::registry::{RegistryStore, StoreError};
use hub_identity::entropy::SystemEntropy;
use hub_identity::node_key::{FileNodeKey, NodeKeyError};

const KEY_FILE: &str = "channel.key";
const HOLD: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the channel key is not usable: {0}")]
    Key(#[from] NodeKeyError),
    #[error("the channel key does not fit a TLS identity")]
    Identity,
    #[error("the state must hold one enrolled node")]
    NotEnrolled,
}

pub struct HubState {
    directory: PathBuf,
    relay: Option<String>,
    pub(crate) registry: RegistryStore,
}

impl HubState {
    pub fn open(directory: &Path, relay: Option<&str>) -> Result<Self, StateError> {
        Ok(Self {
            directory: directory.to_owned(),
            relay: relay.map(str::to_owned),
            registry: RegistryStore::open(directory)?,
        })
    }

    pub fn channels(&self) -> Result<Channels<TcpDialers>, StateError> {
        let key = FileNodeKey::load(&self.key_file())?;
        Channels::new(TcpDialers, key, HOLD).map_err(|_| StateError::Identity)
    }

    pub fn endpoint(&self) -> Result<Endpoint, StateError> {
        match self.registry.load()?.nodes() {
            [node] => Ok(Endpoint {
                relay_address: self.relay_address(&node.endpoint.relay_address),
                ..node.endpoint
            }),
            _ => Err(StateError::NotEnrolled),
        }
    }

    pub(crate) fn relay_address(&self, enrolled: &str) -> String {
        self.relay.as_deref().unwrap_or(enrolled).to_owned()
    }

    pub(crate) fn create_key(&self) -> Result<(), StateError> {
        let path = self.key_file();
        if !path.exists() {
            FileNodeKey::create(&path, &SystemEntropy)?;
        }
        Ok(())
    }

    fn key_file(&self) -> PathBuf {
        self.directory.join(KEY_FILE)
    }
}
