use std::time::{Duration, SystemTime};

use crate::common::Signal;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BootTime(Duration);

impl BootTime {
    pub const UNKNOWN: Self = Self(Duration::MAX);

    #[must_use]
    pub const fn since_boot(elapsed: Duration) -> Self {
        Self(elapsed)
    }

    #[must_use]
    pub const fn saturating_add(self, duration: Duration) -> Self {
        Self(self.0.saturating_add(duration))
    }

    #[must_use]
    pub const fn saturating_since(self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

pub trait Clock: Send + Sync + 'static {
    fn boot_time(&self) -> BootTime;

    fn wall_time(&self) -> SystemTime;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the signal was not accepted by the next hop")]
pub struct SignalUndelivered;

pub trait SignalSink: Send + Sync + 'static {
    fn deliver(&self, signal: Signal)
    -> impl Future<Output = Result<(), SignalUndelivered>> + Send;
}
