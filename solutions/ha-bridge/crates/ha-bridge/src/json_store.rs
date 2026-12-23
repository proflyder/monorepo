use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);
pub const MAX_RECORDS: usize = 20_000;
pub const FILE_VERSION: i64 = 1;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("ledger: read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("ledger: {path} is corrupt: {detail}")]
    Corrupt { path: String, detail: String },
    #[error("ledger: {path} has unsupported version {version}")]
    Unsupported { path: String, version: i64 },
    #[error("ledger: empty event id")]
    EmptyEventId,
    #[error("ledger: empty active alarm source id")]
    EmptyActiveSource,
    #[error("ledger: encode: {0}")]
    Encode(String),
    #[error("ledger: {0}")]
    Io(String),
}

pub trait Versioned {
    fn version(&self) -> i64;
}

#[derive(Debug)]
pub struct JsonStore {
    path: Option<PathBuf>,
}

impl JsonStore {
    #[must_use]
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn load<T: DeserializeOwned + Versioned>(&self) -> Result<Option<T>, LedgerError> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(LedgerError::Read {
                    path: path.display().to_string(),
                    source,
                });
            }
        };
        if data.is_empty() {
            return Ok(None);
        }
        let stored: T = serde_json::from_slice(&data).map_err(|error| LedgerError::Corrupt {
            path: path.display().to_string(),
            detail: error.to_string(),
        })?;
        if stored.version() != FILE_VERSION {
            return Err(LedgerError::Unsupported {
                path: path.display().to_string(),
                version: stored.version(),
            });
        }
        Ok(Some(stored))
    }

    pub fn save<T: Serialize>(&self, content: &T) -> Result<(), LedgerError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(directory)
            .map_err(|error| LedgerError::Io(format!("create directory: {error}")))?;
        let data =
            serde_json::to_vec(content).map_err(|error| LedgerError::Encode(error.to_string()))?;
        let (mut handle, name) = create_temp(directory)?;
        handle
            .write_all(&data)
            .map_err(|error| LedgerError::Io(format!("write temp file: {error}")))?;
        handle
            .sync_all()
            .map_err(|error| LedgerError::Io(format!("sync temp file: {error}")))?;
        drop(handle);
        fs::rename(&name, path).map_err(|error| {
            let _ = fs::remove_file(&name);
            LedgerError::Io(format!("replace {}: {error}", path.display()))
        })?;
        if let Ok(directory) = File::open(directory) {
            let _ = directory.sync_all();
        }
        Ok(())
    }
}

#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
            })
    })
}

pub fn expire<T>(
    records: &mut std::collections::BTreeMap<String, T>,
    now_unix: i64,
    updated: impl Fn(&T) -> i64,
) {
    let retention = i64::try_from(RETENTION.as_secs()).unwrap_or(i64::MAX);
    let cutoff = now_unix.saturating_sub(retention);
    records.retain(|_, record| updated(record) >= cutoff);
    if records.len() <= MAX_RECORDS {
        return;
    }
    let mut order: Vec<(i64, String)> = records
        .iter()
        .map(|(id, record)| (updated(record), id.clone()))
        .collect();
    order.sort();
    for (_, id) in order.into_iter().take(records.len() - MAX_RECORDS) {
        records.remove(&id);
    }
}

fn create_temp(directory: &Path) -> Result<(File, PathBuf), LedgerError> {
    for _ in 0..100 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let name = directory.join(format!(
            ".ledger-{}-{counter}-{nanos}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&name)
        {
            Ok(file) => return Ok((file, name)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(LedgerError::Io(format!("create temp file: {error}")));
            }
        }
    }
    Err(LedgerError::Io(
        "create temp file: too many name collisions".to_owned(),
    ))
}
