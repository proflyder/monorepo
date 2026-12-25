use std::time::Duration;

use rand::RngExt as _;

pub const FIRST_DELAY: Duration = Duration::from_millis(200);
pub const MAX_DELAY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Backoff {
    next: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self { next: FIRST_DELAY }
    }
}

impl Backoff {
    pub fn next_delay(&mut self) -> Duration {
        let limit = self.next;
        self.next = (limit * 2).min(MAX_DELAY);
        jittered(limit)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[must_use]
pub fn jittered(limit: Duration) -> Duration {
    limit.mul_f64(rand::rng().random_range(0.5..=1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_grow_to_the_limit_and_start_again_after_a_reset() {
        let mut backoff = Backoff::default();
        assert!(backoff.next_delay() <= FIRST_DELAY);
        for _ in 0..10 {
            assert!(backoff.next_delay() <= MAX_DELAY);
        }
        assert!(backoff.next_delay() >= MAX_DELAY / 2);
        backoff.reset();
        assert!(backoff.next_delay() <= FIRST_DELAY);
    }
}
