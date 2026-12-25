use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use hub_protocol::port::{BootTime, Clock};

use crate::lock;

#[derive(Debug)]
pub struct ManualClock {
    boot: Mutex<BootTime>,
    wall: Mutex<SystemTime>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self {
            boot: Mutex::new(BootTime::since_boot(Duration::ZERO)),
            wall: Mutex::new(SystemTime::UNIX_EPOCH),
        }
    }
}

impl ManualClock {
    pub fn advance(&self, duration: Duration) {
        let mut boot = lock(&self.boot);
        *boot = boot.saturating_add(duration);
        drop(boot);
        *lock(&self.wall) += duration;
    }

    pub fn set_wall_time(&self, time: SystemTime) {
        *lock(&self.wall) = time;
    }
}

impl Clock for ManualClock {
    fn boot_time(&self) -> BootTime {
        *lock(&self.boot)
    }

    fn wall_time(&self) -> SystemTime {
        *lock(&self.wall)
    }
}
