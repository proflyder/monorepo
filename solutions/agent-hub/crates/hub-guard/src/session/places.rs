use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio_util::sync::CancellationToken;

pub struct Places {
    taken: Mutex<Taken>,
    limit: usize,
}

#[derive(Default)]
struct Taken {
    last: u64,
    waiting: VecDeque<(u64, CancellationToken)>,
}

pub struct Place<'a> {
    places: &'a Places,
    number: u64,
    lost: CancellationToken,
}

impl Places {
    pub fn new(limit: usize) -> Self {
        Self {
            taken: Mutex::default(),
            limit,
        }
    }

    pub fn take(&self) -> Place<'_> {
        let mut taken = self.taken();
        if taken.waiting.len() >= self.limit
            && let Some((_, oldest)) = taken.waiting.pop_front()
        {
            oldest.cancel();
        }
        let lost = CancellationToken::new();
        taken.last += 1;
        let number = taken.last;
        taken.waiting.push_back((number, lost.clone()));
        drop(taken);
        Place {
            places: self,
            number,
            lost,
        }
    }

    fn taken(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Place<'_> {
    pub fn token(&self) -> CancellationToken {
        self.lost.clone()
    }

    pub async fn lost(&self) {
        self.lost.cancelled().await;
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut taken = self.places.taken();
        taken.waiting.retain(|(number, _)| *number != self.number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_place_replaces_the_oldest_one_only_when_all_are_taken() {
        let places = Places::new(2);
        let first = places.take();
        let second = places.take();
        assert!(!first.lost.is_cancelled());
        let third = places.take();
        assert!(first.lost.is_cancelled());
        assert!(!second.lost.is_cancelled() && !third.lost.is_cancelled());
        assert_eq!(places.taken().waiting.len(), 2);
    }

    #[test]
    fn a_place_that_was_given_back_costs_nobody_theirs() {
        let places = Places::new(2);
        let first = places.take();
        drop(places.take());
        let third = places.take();
        assert!(!first.lost.is_cancelled() && !third.lost.is_cancelled());
        drop(first);
        drop(third);
        assert!(places.taken().waiting.is_empty());
    }
}
