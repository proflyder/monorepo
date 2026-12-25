use std::time::SystemTime;

use hub_protocol::port::{BootTime, Clock};

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn boot_time(&self) -> BootTime {
        system::since_boot_with_suspend().map_or(BootTime::UNKNOWN, BootTime::since_boot)
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod system {
    use std::time::Duration;

    use rustix::time::{ClockId, clock_gettime};

    pub fn since_boot_with_suspend() -> Option<Duration> {
        clock_gettime(ClockId::Boottime).try_into().ok()
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
mod system {
    use std::time::Duration;

    pub fn since_boot_with_suspend() -> Option<Duration> {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &raw mut time) };
        let seconds = u64::try_from(time.tv_sec).ok()?;
        let nanoseconds = u32::try_from(time.tv_nsec).ok()?;
        (status == 0).then(|| Duration::new(seconds, nanoseconds))
    }
}

#[cfg(windows)]
mod system {
    use std::time::Duration;

    windows_link::link!("kernel32.dll" "system" fn GetTickCount64() -> u64);

    pub fn since_boot_with_suspend() -> Option<Duration> {
        Some(Duration::from_millis(unsafe { GetTickCount64() }))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_boot_clock_runs_and_is_not_the_failure_value() {
        let first = SystemClock.boot_time();
        std::thread::sleep(Duration::from_millis(20));
        let elapsed = SystemClock.boot_time().saturating_since(first);
        assert!(elapsed >= Duration::from_millis(15), "{elapsed:?}");
        assert_ne!(first, BootTime::UNKNOWN);
    }
}
