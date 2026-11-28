use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio_util::sync::CancellationToken;

use crate::runner::{RunnerError, SessionHandle, SessionId, SessionSpec};

struct Entry {
    handle: SessionHandle,
    active: Option<CancellationToken>,
}

#[derive(Default)]
pub struct SessionTable {
    entries: Mutex<HashMap<SessionId, Entry>>,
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

impl Drop for TurnGuard {
    fn drop(&mut self) {
        if let Some(entry) = self.table.lock().get_mut(&self.handle.id) {
            entry.active = None;
        }
    }
}

impl SessionTable {
    fn lock(&self) -> MutexGuard<'_, HashMap<SessionId, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start(&self, instance: &str, spec: &SessionSpec) -> Result<SessionHandle, RunnerError> {
        let id = SessionId::derive(instance, &spec.conversation, spec.generation);
        let mut entries = self.lock();
        if entries.contains_key(&id) {
            return Err(RunnerError::SessionExists(id));
        }
        let handle = SessionHandle {
            id: id.clone(),
            channel: spec.channel.clone(),
            established: false,
            native_id: None,
        };
        entries.insert(
            id,
            Entry {
                handle: handle.clone(),
                active: None,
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
