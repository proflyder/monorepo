use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use crate::runner::FailureKind;

const KEPT: usize = 64;

#[derive(Default)]
pub struct Failures {
    recent: Mutex<VecDeque<(String, FailureKind)>>,
}

impl Failures {
    pub fn note(&self, reply: &str, kind: FailureKind) {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        if recent.len() == KEPT {
            recent.pop_front();
        }
        recent.push_back((reply.to_owned(), kind));
    }

    #[must_use]
    pub fn of(&self, reply: &str) -> Option<FailureKind> {
        self.recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(id, _)| id == reply)
            .map(|(_, kind)| *kind)
    }
}
