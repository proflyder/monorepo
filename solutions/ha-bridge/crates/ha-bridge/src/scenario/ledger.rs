use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::json_store::{
    Clock, FILE_VERSION, JsonStore, LedgerError, Versioned, expire, system_clock,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Started,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    #[serde(rename = "scenarioId", default)]
    pub scenario_id: String,
    pub state: RunState,
    #[serde(rename = "updatedUnix", default)]
    pub updated_unix: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    New,
    Interrupted,
    Completed,
}

#[derive(Debug, Serialize, Deserialize)]
struct FileFormat {
    #[serde(default)]
    version: i64,
    #[serde(default)]
    runs: BTreeMap<String, RunRecord>,
}

impl Versioned for FileFormat {
    fn version(&self) -> i64 {
        self.version
    }
}

pub struct ScenarioLedger {
    store: JsonStore,
    inner: Mutex<BTreeMap<String, RunRecord>>,
    clock: Clock,
}

impl std::fmt::Debug for ScenarioLedger {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScenarioLedger")
            .field("path", &self.store.path())
            .field("len", &self.inner.lock().map_or(0, |runs| runs.len()))
            .finish()
    }
}

impl ScenarioLedger {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LedgerError> {
        let clock = system_clock();
        Self::open_with_clock(path, move || (clock.as_ref())())
    }

    pub fn open_with_clock(
        path: impl AsRef<Path>,
        clock: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Result<Self, LedgerError> {
        let ledger = Self::with_store(Some(path.as_ref().to_path_buf()), Arc::new(clock));
        if let Some(stored) = ledger.store.load::<FileFormat>()? {
            let mut runs = stored.runs;
            expire(&mut runs, (ledger.clock.as_ref())(), |run| run.updated_unix);
            *ledger.lock() = runs;
        }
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
            inner: Mutex::new(BTreeMap::new()),
            clock,
        }
    }

    pub fn start(&self, event_id: &str, scenario_id: &str) -> Result<Start, LedgerError> {
        if event_id.is_empty() {
            return Err(LedgerError::EmptyEventId);
        }
        let mut inner = self.lock();
        if let Some(record) = inner.get(event_id) {
            return Ok(match record.state {
                RunState::Started => Start::Interrupted,
                RunState::Completed => Start::Completed,
            });
        }
        inner.insert(
            event_id.to_owned(),
            RunRecord {
                scenario_id: scenario_id.to_owned(),
                state: RunState::Started,
                updated_unix: (self.clock.as_ref())(),
            },
        );
        self.save(&mut inner)?;
        drop(inner);
        Ok(Start::New)
    }

    pub fn complete(&self, event_id: &str) -> Result<(), LedgerError> {
        if event_id.is_empty() {
            return Err(LedgerError::EmptyEventId);
        }
        let now = (self.clock.as_ref())();
        let mut inner = self.lock();
        inner
            .entry(event_id.to_owned())
            .and_modify(|record| {
                record.state = RunState::Completed;
                record.updated_unix = now;
            })
            .or_insert(RunRecord {
                scenario_id: String::new(),
                state: RunState::Completed,
                updated_unix: now,
            });
        self.save(&mut inner)?;
        drop(inner);
        Ok(())
    }

    #[must_use]
    pub fn state(&self, event_id: &str) -> Option<RunState> {
        self.lock().get(event_id).map(|record| record.state)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, RunRecord>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, runs: &mut BTreeMap<String, RunRecord>) -> Result<(), LedgerError> {
        expire(runs, (self.clock.as_ref())(), |run| run.updated_unix);
        self.store.save(&FileFormat {
            version: FILE_VERSION,
            runs: runs.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use tempfile::tempdir;

    use super::{RunState, ScenarioLedger, Start};

    fn ledger() -> (ScenarioLedger, Arc<AtomicI64>) {
        let clock = Arc::new(AtomicI64::new(1_800_000_000));
        let view = Arc::clone(&clock);
        (
            ScenarioLedger::memory_with_clock(move || view.load(Ordering::SeqCst)),
            clock,
        )
    }

    #[test]
    fn the_first_start_claims_and_a_second_one_is_interrupted() {
        let (ledger, _clock) = ledger();
        assert_eq!(ledger.start("ev_1", "sc_1").expect("start"), Start::New);
        assert_eq!(
            ledger.start("ev_1", "sc_1").expect("again"),
            Start::Interrupted
        );
        assert_eq!(ledger.state("ev_1"), Some(RunState::Started));
    }

    #[test]
    fn completion_suppresses_a_replay_without_marking_it_interrupted() {
        let (ledger, _clock) = ledger();
        ledger.start("ev_1", "sc_1").expect("start");
        ledger.complete("ev_1").expect("complete");
        assert_eq!(ledger.state("ev_1"), Some(RunState::Completed));
        assert_eq!(
            ledger.start("ev_1", "sc_1").expect("again"),
            Start::Completed
        );
    }

    #[test]
    fn a_started_record_survives_a_reopen() {
        let directory = tempdir().expect("tempdir");
        let path = directory.path().join("scenario-ledger.json");
        {
            let ledger = ScenarioLedger::open(&path).expect("open");
            assert_eq!(ledger.start("ev_1", "sc_1").expect("start"), Start::New);
        }
        let ledger = ScenarioLedger::open(&path).expect("reopen");
        assert_eq!(
            ledger.start("ev_1", "sc_1").expect("after restart"),
            Start::Interrupted
        );
        let raw = std::fs::read_to_string(&path).expect("read");
        assert!(raw.contains("\"started\""));
        assert!(raw.contains("\"scenarioId\":\"sc_1\""));
    }

    #[test]
    fn a_corrupt_file_is_an_error() {
        let directory = tempdir().expect("tempdir");
        let path = directory.path().join("scenario-ledger.json");
        std::fs::write(&path, b"{not json").expect("write");
        assert!(ScenarioLedger::open(&path).is_err());
    }

    #[test]
    fn records_older_than_the_retention_are_pruned() {
        let (ledger, clock) = ledger();
        ledger.start("ev_old", "sc_1").expect("start");
        ledger.complete("ev_old").expect("complete");
        clock.fetch_add(31 * 24 * 60 * 60, Ordering::SeqCst);
        ledger.start("ev_new", "sc_2").expect("start");
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger.state("ev_old"), None);
    }
}
