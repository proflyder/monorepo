use std::time::{Duration, SystemTime};

use hub_protocol::channel::ClockFault;
use hub_protocol::port::{BootTime, Clock};

use crate::unix_ms;

const EARLIEST_UNIX_MS: i64 = 1_767_225_600_000;
const TOLERATED_STEP: Duration = Duration::from_mins(5);

pub fn fault(clock: &dyn Clock, latest_record_unix_ms: i64) -> ClockFault {
    if clock.boot_time() == BootTime::UNKNOWN {
        ClockFault::CLOCK_FAULT_BOOT_TIME
    } else if is_behind(clock.wall_time(), latest_record_unix_ms) {
        ClockFault::CLOCK_FAULT_WALL_TIME
    } else {
        ClockFault::CLOCK_FAULT_UNSPECIFIED
    }
}

fn is_behind(now: SystemTime, latest_record_unix_ms: i64) -> bool {
    unix_ms(now) < EARLIEST_UNIX_MS || unix_ms(now + TOLERATED_STEP) < latest_record_unix_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::from_unix_ms;

    struct Reads(BootTime, i64);

    impl Clock for Reads {
        fn boot_time(&self) -> BootTime {
            self.0
        }

        fn wall_time(&self) -> SystemTime {
            from_unix_ms(self.1)
        }
    }

    #[test]
    fn the_fault_names_the_clock_that_is_wrong() {
        let boot = BootTime::since_boot(Duration::from_secs(1));
        let early = Reads(boot, EARLIEST_UNIX_MS - 1);
        assert_eq!(fault(&early, 0), ClockFault::CLOCK_FAULT_WALL_TIME);
        let clock = Reads(boot, EARLIEST_UNIX_MS);
        let step = i64::try_from(TOLERATED_STEP.as_millis()).expect("step");
        let latest = EARLIEST_UNIX_MS + step;
        assert_eq!(fault(&clock, latest), ClockFault::CLOCK_FAULT_UNSPECIFIED);
        assert_eq!(fault(&clock, latest + 1), ClockFault::CLOCK_FAULT_WALL_TIME);
    }

    #[test]
    fn a_missing_boot_clock_comes_first() {
        let clock = Reads(BootTime::UNKNOWN, 0);
        assert_eq!(fault(&clock, 0), ClockFault::CLOCK_FAULT_BOOT_TIME);
    }
}
