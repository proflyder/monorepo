use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio_util::sync::CancellationToken;

pub struct Gate(Mutex<Option<CancellationToken>>);

impl Default for Gate {
    fn default() -> Self {
        Self(Mutex::new(Some(CancellationToken::new())))
    }
}

impl Gate {
    pub fn open(&self) {
        self.state().get_or_insert_default();
    }

    pub fn close(&self) {
        if let Some(streams) = self.state().take() {
            streams.cancel();
        }
    }

    pub(super) fn pass(&self) -> Option<CancellationToken> {
        self.state().clone()
    }

    fn state(&self) -> MutexGuard<'_, Option<CancellationToken>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_ends_what_passed_and_opening_starts_anew() {
        let gate = Gate::default();
        let first = gate.pass().expect("open");
        gate.open();
        assert!(!first.is_cancelled());
        gate.close();
        assert!(first.is_cancelled() && gate.pass().is_none());
        gate.open();
        assert!(!gate.pass().expect("open").is_cancelled());
    }
}
