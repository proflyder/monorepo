use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::Duration;

use hub_protocol::port::BootTime;

use crate::lock;

const FREE_FAILURES: u32 = 5;
const FIRST_BLOCK: Duration = Duration::from_secs(60);
const LONGEST_BLOCK: Duration = Duration::from_secs(3600);
const MAX_DOUBLINGS: u32 = 6;
const SHORTEST_INTERVAL: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("blocked for {} s", .0.as_secs())]
pub struct Blocked(pub Duration);

#[derive(Debug, Default)]
struct Failures {
    count: u32,
    blocked_until: Option<BootTime>,
}

#[derive(Debug)]
pub struct Lockout<K>(Mutex<HashMap<K, Failures>>);

impl<K> Default for Lockout<K> {
    fn default() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}

impl<K: Eq + Hash + Clone> Lockout<K> {
    pub fn check(&self, key: &K, now: BootTime) -> Result<(), Blocked> {
        let remaining = lock(&self.0)
            .get(key)
            .and_then(|failures| failures.blocked_until)
            .map_or(Duration::ZERO, |until| until.saturating_since(now));
        if remaining.is_zero() {
            Ok(())
        } else {
            Err(Blocked(remaining))
        }
    }

    pub fn failure(&self, key: &K, now: BootTime) {
        let mut entries = lock(&self.0);
        let failures = entries.entry(key.clone()).or_default();
        failures.count = failures.count.saturating_add(1);
        if let Some(extra) = failures.count.checked_sub(FREE_FAILURES) {
            let block = (FIRST_BLOCK * (1 << extra.min(MAX_DOUBLINGS))).min(LONGEST_BLOCK);
            failures.blocked_until = Some(now.saturating_add(block));
        }
        drop(entries);
    }

    pub fn forget(&self, key: &K) {
        lock(&self.0).remove(key);
    }
}

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    updated: BootTime,
}

#[derive(Debug)]
pub struct RateLimit<K> {
    burst: f64,
    per_second: f64,
    buckets: Mutex<HashMap<K, Bucket>>,
}

impl<K: Eq + Hash + Clone> RateLimit<K> {
    #[must_use]
    pub fn new(burst: u32, per_second: u32) -> Self {
        Self::with_rate(burst, f64::from(per_second.max(1)))
    }

    #[must_use]
    pub fn one_every(interval: Duration, burst: u32) -> Self {
        Self::with_rate(burst, interval.max(SHORTEST_INTERVAL).as_secs_f64().recip())
    }

    fn with_rate(burst: u32, per_second: f64) -> Self {
        Self {
            burst: f64::from(burst),
            per_second,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn allow(&self, key: &K, now: BootTime) -> bool {
        let mut buckets = lock(&self.buckets);
        let bucket = buckets.entry(key.clone()).or_insert(Bucket {
            tokens: self.burst,
            updated: now,
        });
        let gained = now.saturating_since(bucket.updated).as_secs_f64() * self.per_second;
        bucket.tokens = (bucket.tokens + gained).min(self.burst);
        bucket.updated = now;
        let allowed = bucket.tokens >= 1.0;
        if allowed {
            bucket.tokens -= 1.0;
        }
        drop(buckets);
        allowed
    }

    pub fn forget(&self, key: &K) {
        lock(&self.buckets).remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    #[test]
    fn the_fifth_failure_blocks_and_each_further_one_doubles_the_time() {
        let lockout = Lockout::default();
        for _ in 0..4 {
            lockout.failure(&1, at(0));
        }
        assert_eq!(lockout.check(&1, at(0)), Ok(()));
        for block in [60, 120, 240, 480, 960, 1920, 3600, 3600] {
            lockout.failure(&1, at(0));
            assert_eq!(
                lockout.check(&1, at(0)),
                Err(Blocked(Duration::from_secs(block)))
            );
        }
        assert_eq!(lockout.check(&2, at(0)), Ok(()));
        assert_eq!(lockout.check(&1, at(3600)), Ok(()));
        lockout.forget(&1);
        assert_eq!(lockout.check(&1, at(0)), Ok(()));
    }

    #[test]
    fn a_rate_limit_refills_with_time() {
        let limit = RateLimit::new(2, 1);
        assert!(limit.allow(&1, at(0)));
        assert!(limit.allow(&1, at(0)));
        assert!(!limit.allow(&1, at(0)));
        assert!(limit.allow(&2, at(0)));
        assert!(limit.allow(&1, at(1)));
        assert!(!limit.allow(&1, at(1)));
        limit.forget(&1);
        assert!(limit.allow(&1, at(1)));
    }

    #[test]
    fn a_slow_limit_gives_one_place_per_interval() {
        let limit = RateLimit::one_every(Duration::from_mins(5), 1);
        assert!(limit.allow(&1, at(0)));
        assert!(!limit.allow(&1, at(299)));
        assert!(limit.allow(&1, at(600)));
    }
}
