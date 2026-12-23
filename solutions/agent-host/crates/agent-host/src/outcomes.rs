use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use crate::runner::{Event, FailureKind};

const KEPT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    None,
    Started,
    Failed,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub failure: Option<FailureKind>,
    pub write: Write,
}

impl Outcome {
    const EMPTY: Self = Self {
        failure: None,
        write: Write::None,
    };

    fn follow(&mut self, event: &Event, is_write: impl Fn(&str) -> bool) {
        match event {
            Event::Failed { kind, .. } => self.failure = Some(*kind),
            Event::ToolStarted { name, .. } if self.write != Write::Done && is_write(name) => {
                self.write = Write::Started;
            }
            Event::ToolCompleted { name, ok, .. }
                if self.write != Write::Done && is_write(name) =>
            {
                self.write = if *ok { Write::Done } else { Write::Failed };
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Outcomes {
    recent: Mutex<VecDeque<(String, Outcome)>>,
}

impl Outcomes {
    pub fn begin(&self, reply: &str) {
        self.change(reply, |outcome| *outcome = Outcome::EMPTY);
    }

    pub fn follow(&self, reply: &str, event: &Event, is_write: impl Fn(&str) -> bool) {
        self.change(reply, |outcome| outcome.follow(event, is_write));
    }

    fn change(&self, reply: &str, change: impl FnOnce(&mut Outcome)) {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, outcome)) = recent.iter_mut().find(|(id, _)| id == reply) {
            return change(outcome);
        }
        let mut outcome = Outcome::EMPTY;
        change(&mut outcome);
        if recent.len() == KEPT {
            recent.pop_front();
        }
        recent.push_back((reply.to_owned(), outcome));
    }

    #[must_use]
    pub fn of(&self, reply: &str) -> Option<Outcome> {
        self.recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(id, _)| id == reply)
            .map(|(_, outcome)| *outcome)
    }
}
