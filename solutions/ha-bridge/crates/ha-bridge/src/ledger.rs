use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

pub use crate::json_store::LedgerError;
use crate::json_store::{Clock, FILE_VERSION, JsonStore, Versioned, expire, system_clock};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    #[serde(rename = "eventId", default)]
    pub event_id: String,
    #[serde(rename = "sourceId", default)]
    pub source_id: String,
    #[serde(rename = "action", default)]
    pub action: String,
    #[serde(rename = "script", default)]
    pub script: String,
    #[serde(rename = "completedUnix", default)]
    pub completed_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveAlarm {
    #[serde(rename = "sourceId", default)]
    pub source_id: String,
    #[serde(rename = "eventId", default)]
    pub event_id: String,
    #[serde(rename = "occurrenceUnix", default, skip_serializing_if = "is_zero")]
    pub occurrence_unix: i64,
    #[serde(rename = "fireDueUnix", default, skip_serializing_if = "is_zero")]
    pub fire_due_unix: i64,
    #[serde(rename = "sinceUnix", default)]
    pub since_unix: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

#[derive(Debug, Serialize, Deserialize)]
struct FileFormat {
    #[serde(default)]
    version: i64,
    #[serde(default)]
    receipts: BTreeMap<String, Receipt>,
    #[serde(
        rename = "activeAlarm",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    active_alarm: Option<ActiveAlarm>,
}

impl Versioned for FileFormat {
    fn version(&self) -> i64 {
        self.version
    }
}

#[derive(Debug, Default)]
struct Inner {
    receipts: BTreeMap<String, Receipt>,
    active: Option<ActiveAlarm>,
}

impl Inner {
    fn snapshot(&self) -> FileFormat {
        FileFormat {
            version: FILE_VERSION,
            receipts: self.receipts.clone(),
            active_alarm: self.active.clone(),
        }
    }
}

pub struct Ledger {
    store: JsonStore,
    inner: Mutex<Inner>,
    clock: Clock,
}

impl std::fmt::Debug for Ledger {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Ledger")
            .field("path", &self.store.path())
            .field(
                "len",
                &self.inner.lock().map_or(0, |inner| inner.receipts.len()),
            )
            .finish()
    }
}

impl Ledger {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LedgerError> {
        let clock = system_clock();
        Self::open_with_clock(path, move || (clock.as_ref())())
    }

    pub fn open_with_clock(
        path: impl AsRef<Path>,
        clock: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Result<Self, LedgerError> {
        let ledger = Self::with_store(Some(path.as_ref().to_path_buf()), Arc::new(clock));
        ledger.load()?;
        Ok(ledger)
    }

    #[must_use]
    pub fn memory() -> Self {
        Self::with_store(None, system_clock())
    }

    #[must_use]
    pub fn memory_with_clock(clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self::with_store(None, Arc::new(clock))
    }

    fn with_store(path: Option<PathBuf>, clock: Clock) -> Self {
        Self {
            store: JsonStore::new(path),
            inner: Mutex::new(Inner::default()),
            clock,
        }
    }

    #[must_use]
    pub fn seen(&self, event_id: &str) -> bool {
        if event_id.is_empty() {
            return false;
        }
        self.lock().receipts.contains_key(event_id)
    }

    pub fn record(&self, receipt: Receipt) -> Result<(), LedgerError> {
        if receipt.event_id.is_empty() {
            return Err(LedgerError::EmptyEventId);
        }
        let receipt = self.stamp(receipt);
        self.update(|inner| {
            inner.receipts.insert(receipt.event_id.clone(), receipt);
        })
    }

    #[must_use]
    pub fn active_alarm(&self) -> Option<ActiveAlarm> {
        self.lock()
            .active
            .as_ref()
            .filter(|active| !active.source_id.is_empty())
            .cloned()
    }

    pub fn record_start(&self, receipt: Receipt, active: ActiveAlarm) -> Result<(), LedgerError> {
        if receipt.event_id.is_empty() {
            return Err(LedgerError::EmptyEventId);
        }
        if active.source_id.is_empty() {
            return Err(LedgerError::EmptyActiveSource);
        }
        let receipt = self.stamp(receipt);
        let mut marker = active;
        if marker.since_unix == 0 {
            marker.since_unix = (self.clock.as_ref())();
        }
        self.update(|inner| {
            inner.receipts.insert(receipt.event_id.clone(), receipt);
            inner.active = Some(marker);
        })
    }

    pub fn record_stop(
        &self,
        receipt: Receipt,
        expect_source_id: &str,
    ) -> Result<bool, LedgerError> {
        if receipt.event_id.is_empty() {
            return Err(LedgerError::EmptyEventId);
        }
        let receipt = self.stamp(receipt);
        self.update(|inner| {
            inner.receipts.insert(receipt.event_id.clone(), receipt);
            inner
                .active
                .take_if(|active| active.source_id == expect_source_id)
                .is_some()
        })
    }

    #[must_use]
    pub fn now_unix(&self) -> i64 {
        (self.clock.as_ref())()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().receipts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stamp(&self, mut receipt: Receipt) -> Receipt {
        if receipt.completed_unix == 0 {
            receipt.completed_unix = (self.clock.as_ref())();
        }
        receipt
    }

    fn update<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> Result<T, LedgerError> {
        let mut inner = self.lock();
        let result = change(&mut inner);
        expire(&mut inner.receipts, self.now_unix(), |receipt| {
            receipt.completed_unix
        });
        self.store.save(&inner.snapshot())?;
        drop(inner);
        Ok(result)
    }

    fn load(&self) -> Result<(), LedgerError> {
        let Some(stored) = self.store.load::<FileFormat>()? else {
            return Ok(());
        };
        let mut loaded = Inner {
            receipts: stored.receipts,
            active: stored
                .active_alarm
                .filter(|active| !active.source_id.is_empty()),
        };
        for (id, receipt) in &mut loaded.receipts {
            if receipt.event_id.is_empty() {
                receipt.event_id.clone_from(id);
            }
        }
        expire(&mut loaded.receipts, self.now_unix(), |receipt| {
            receipt.completed_unix
        });
        *self.lock() = loaded;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use tempfile::tempdir;

    use super::{ActiveAlarm, Ledger, Receipt};

    fn receipt(event_id: &str, completed_unix: i64) -> Receipt {
        Receipt {
            event_id: event_id.to_owned(),
            source_id: "alarm-1".to_owned(),
            action: "FIRE".to_owned(),
            script: "alarm_start".to_owned(),
            completed_unix,
        }
    }

    #[test]
    fn record_persists_with_mode_0600_and_reopens() {
        let directory = tempdir().expect("tempdir");
        let path = directory.path().join("state/ledger.json");
        let ledger = Ledger::open_with_clock(&path, || 1_700_000_000).expect("open");
        assert!(!ledger.seen("evt-1"));
        ledger.record(receipt("evt-1", 0)).expect("record");
        assert!(ledger.seen("evt-1"));

        let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "ledger mode");

        let reopened = Ledger::open_with_clock(&path, || 1_700_000_000).expect("reopen");
        assert!(reopened.seen("evt-1"));
        assert_eq!(reopened.len(), 1);

        let leftovers: Vec<_> = std::fs::read_dir(directory.path().join("state"))
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".ha-bridge-ledger-")
            })
            .collect();
        assert!(leftovers.is_empty(), "temporary files left behind");
    }

    #[test]
    fn active_alarm_is_cleared_only_on_a_matching_stop() {
        let ledger = Ledger::memory_with_clock(|| 1_700_000_000);
        let active = ActiveAlarm {
            source_id: "alarm-a".to_owned(),
            event_id: "evt-fire".to_owned(),
            occurrence_unix: 10,
            fire_due_unix: 20,
            since_unix: 0,
        };
        ledger
            .record_start(receipt("evt-fire", 0), active)
            .expect("record start");
        let stored = ledger.active_alarm().expect("active");
        assert_eq!(stored.since_unix, 1_700_000_000);

        let cleared = ledger
            .record_stop(receipt("evt-other-stop", 0), "alarm-b")
            .expect("record stop");
        assert!(!cleared);
        assert!(ledger.active_alarm().is_some());

        let cleared = ledger
            .record_stop(receipt("evt-stop", 0), "alarm-a")
            .expect("record stop");
        assert!(cleared);
        assert!(ledger.active_alarm().is_none());
    }

    #[test]
    fn empty_ids_are_rejected_before_io() {
        let ledger = Ledger::memory();
        assert!(ledger.record(receipt("", 0)).is_err());
        assert!(
            ledger
                .record_start(
                    receipt("evt", 0),
                    ActiveAlarm {
                        source_id: String::new(),
                        event_id: "evt".to_owned(),
                        occurrence_unix: 0,
                        fire_due_unix: 0,
                        since_unix: 0,
                    },
                )
                .is_err()
        );
    }
}
