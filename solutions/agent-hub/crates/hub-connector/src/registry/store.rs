use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use super::file::{decode, encode};
use super::{FormatError, Registry, RegistryError};

const FILE: &str = "nodes.json";
const NEW_FILE: &str = "nodes.json.new";
const WRITE_LOCK: &str = "nodes.lock";
const AGENT_LOCK: &str = "agent.lock";
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the list of nodes cannot be read or written: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("another connector of this user is running")]
    Running,
}

#[derive(Clone, Debug)]
pub struct RegistryStore {
    directory: PathBuf,
}

#[derive(Debug)]
pub struct AgentLock {
    _file: File,
}

impl RegistryStore {
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(directory)?;
        Ok(Self {
            directory: directory.to_owned(),
        })
    }

    pub fn load(&self) -> Result<Registry, StoreError> {
        let file = match File::open(self.directory.join(FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Registry::default());
            }
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(FormatError.into());
        }
        Ok(decode(&bytes)?)
    }

    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Registry) -> Result<T, RegistryError>,
    ) -> Result<T, StoreError> {
        let lock = File::create(self.directory.join(WRITE_LOCK))?;
        lock.lock()?;
        let mut registry = self.load()?;
        let before = registry.clone();
        let result = change(&mut registry)?;
        if registry != before {
            self.save(&registry)?;
        }
        Ok(result)
    }

    fn save(&self, registry: &Registry) -> Result<(), StoreError> {
        let new = self.directory.join(NEW_FILE);
        let mut file = File::create(&new)?;
        file.write_all(&encode(registry))?;
        file.sync_all()?;
        drop(file);
        fs::rename(new, self.directory.join(FILE))?;
        Ok(())
    }

    pub fn lock_agent(&self) -> Result<AgentLock, StoreError> {
        let file = File::create(self.directory.join(AGENT_LOCK))?;
        match file.try_lock() {
            Ok(()) => Ok(AgentLock { _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(StoreError::Running),
            Err(fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}
