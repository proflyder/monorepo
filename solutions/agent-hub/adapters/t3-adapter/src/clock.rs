use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hub_protocol::port::{BootTime, Clock};

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn boot_time(&self) -> BootTime {
        BootTime::since_boot(system::since_boot())
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(unix)]
mod system {
    use std::time::Duration;

    use rustix::time::{ClockId, clock_gettime};

    #[cfg(target_os = "linux")]
    const SINCE_BOOT: ClockId = ClockId::Boottime;
    #[cfg(not(target_os = "linux"))]
    const SINCE_BOOT: ClockId = ClockId::Monotonic;

    pub fn since_boot() -> Duration {
        let now = clock_gettime(SINCE_BOOT);
        Duration::new(
            u64::try_from(now.tv_sec).unwrap_or_default(),
            u32::try_from(now.tv_nsec).unwrap_or_default(),
        )
    }
}

#[cfg(windows)]
mod system {
    pub use windows_owner::clock::since_boot_with_suspend as since_boot;
}

pub fn unix_ms(clock: &impl Clock) -> i64 {
    clock
        .wall_time()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}

#[must_use]
pub fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_clock_moves_forward() {
        let before = SystemClock.boot_time();
        let after = SystemClock.boot_time();
        assert!(after >= before);
        assert!(unix_ms(&SystemClock) > 1_700_000_000_000);
    }
}
