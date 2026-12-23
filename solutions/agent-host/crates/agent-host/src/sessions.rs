use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::runner::{RunnerError, SessionHandle, SessionId, SessionSpec};

struct Entry {
    handle: SessionHandle,
    active: Option<CancellationToken>,
    forgotten: bool,
}

#[derive(Default)]
pub struct SessionTable {
    entries: Mutex<HashMap<SessionId, Entry>>,
    released: tokio::sync::Notify,
}

pub struct TurnGuard {
    table: Arc<SessionTable>,
    pub handle: SessionHandle,
    pub cancel: CancellationToken,
}

impl TurnGuard {
    pub fn established(&mut self, native_id: Option<String>) {
        self.handle.established = true;
        if native_id.is_some() {
            self.handle.native_id = native_id;
        }
        let mut entries = self.table.lock();
        if let Some(entry) = entries.get_mut(&self.handle.id) {
            entry.handle.established = true;
            if self.handle.native_id.is_some() {
                entry.handle.native_id.clone_from(&self.handle.native_id);
            }
        }
    }
}

impl TurnGuard {
    pub fn prompted(&mut self, fingerprint: Option<String>) {
        self.handle.prompt = fingerprint;
        if let Some(entry) = self.table.lock().get_mut(&self.handle.id) {
            entry.handle.prompt.clone_from(&self.handle.prompt);
        }
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        let mut entries = self.table.lock();
        if let Some(entry) = entries.get_mut(&self.handle.id) {
            entry.active = None;
            if entry.forgotten {
                entries.remove(&self.handle.id);
            }
        }
        drop(entries);
        self.table.released.notify_waiters();
    }
}

impl SessionTable {
    fn lock(&self) -> MutexGuard<'_, HashMap<SessionId, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(&self, spec: &SessionSpec) -> Result<SessionHandle, RunnerError> {
        let id = spec.id.clone();
        let mut entries = self.lock();
        if entries.contains_key(&id) {
            return Err(RunnerError::SessionExists(id));
        }
        let handle = SessionHandle {
            id: id.clone(),
            channel: spec.channel.clone(),
            established: false,
            native_id: None,
            prompt: None,
        };
        entries.insert(
            id,
            Entry {
                handle: handle.clone(),
                active: None,
                forgotten: false,
            },
        );
        drop(entries);
        Ok(handle)
    }

    pub fn resume(&self, handle: SessionHandle) -> SessionHandle {
        self.lock()
            .entry(handle.id.clone())
            .or_insert(Entry {
                handle,
                active: None,
                forgotten: false,
            })
            .handle
            .clone()
    }

    pub fn get(&self, id: &SessionId) -> Option<SessionHandle> {
        self.lock().get(id).map(|entry| entry.handle.clone())
    }

    pub fn begin_turn(self: &Arc<Self>, id: &SessionId) -> Result<TurnGuard, RunnerError> {
        let mut entries = self.lock();
        let entry = entries
            .get_mut(id)
            .ok_or_else(|| RunnerError::UnknownSession(id.clone()))?;
        if entry.active.is_some() {
            return Err(RunnerError::Busy(id.clone()));
        }
        let cancel = CancellationToken::new();
        entry.active = Some(cancel.clone());
        let handle = entry.handle.clone();
        drop(entries);
        Ok(TurnGuard {
            table: Arc::clone(self),
            handle,
            cancel,
        })
    }

    pub async fn queue_turn(
        self: &Arc<Self>,
        id: &SessionId,
        wait: Duration,
    ) -> Result<TurnGuard, RunnerError> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let released = self.released.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            match self.begin_turn(id) {
                Err(RunnerError::Busy(_)) => {
                    if tokio::time::timeout_at(deadline, released).await.is_err() {
                        return Err(RunnerError::Busy(id.clone()));
                    }
                }
                other => return other,
            }
        }
    }

    pub fn forget(&self, id: &SessionId) {
        let mut entries = self.lock();
        if let Some(entry) = entries.get_mut(id) {
            if entry.active.is_some() {
                entry.forgotten = true;
            } else {
                entries.remove(id);
            }
        }
    }

    pub fn cancel(&self, id: &SessionId) -> Result<bool, RunnerError> {
        let token = self
            .lock()
            .get(id)
            .ok_or_else(|| RunnerError::UnknownSession(id.clone()))?
            .active
            .clone();
        Ok(token.is_some_and(|token| {
            token.cancel();
            true
        }))
    }

    pub fn cancel_all(&self) {
        for entry in self.lock().values() {
            if let Some(token) = &entry.active {
                token.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_queued_turn_starts_only_after_the_running_one_releases_the_session() {
        let table = Arc::new(SessionTable::default());
        let handle = table
            .start(&SessionSpec::new("tracks", "app"))
            .expect("start");
        let running = table.begin_turn(&handle.id).expect("first");
        let queued = {
            let table = Arc::clone(&table);
            let id = handle.id.clone();
            tokio::spawn(
                async move { table.queue_turn(&id, Duration::from_secs(60)).await.is_ok() },
            )
        };
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(!queued.is_finished());
        drop(running);
        assert!(queued.await.expect("queued"));
        let held = table.begin_turn(&handle.id).expect("free again");
        assert!(matches!(
            table.queue_turn(&handle.id, Duration::ZERO).await,
            Err(RunnerError::Busy(_))
        ));
        table.forget(&handle.id);
        assert!(table.get(&handle.id).is_some());
        drop(held);
        assert!(table.get(&handle.id).is_none());
    }
}
