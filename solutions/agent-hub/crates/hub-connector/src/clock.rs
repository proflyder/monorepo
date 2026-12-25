use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hub_protocol::channel::{ClockFault, NodeStatus};

use crate::duration::show_seconds;

const TOLERATED_DIFFERENCE: Duration = Duration::from_mins(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClockProblem {
    #[error("the node cannot read its boot clock and keeps all access closed")]
    NodeBootClock,
    #[error("the date on the node is wrong")]
    NodeWallClock,
    #[error("the clocks of this device and the node differ by {}", show_seconds(*.0))]
    Difference(u32),
}

impl ClockProblem {
    #[must_use]
    pub fn find(status: &NodeStatus, now: SystemTime) -> Option<Self> {
        match status.clock_fault.as_known() {
            Some(ClockFault::CLOCK_FAULT_BOOT_TIME) => Some(Self::NodeBootClock),
            Some(ClockFault::CLOCK_FAULT_WALL_TIME) => Some(Self::NodeWallClock),
            Some(ClockFault::CLOCK_FAULT_UNSPECIFIED) | None => difference(status.at_unix_ms, now),
        }
    }
}

fn difference(node_unix_ms: i64, now: SystemTime) -> Option<ClockProblem> {
    let node = u64::try_from(node_unix_ms).ok().filter(|time| *time > 0)?;
    let own = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let difference = own.abs_diff(Duration::from_millis(node));
    let seconds = u32::try_from(difference.as_secs()).unwrap_or(u32::MAX);
    (difference > TOLERATED_DIFFERENCE).then_some(ClockProblem::Difference(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(clock_fault: ClockFault, at_unix_ms: i64) -> Option<ClockProblem> {
        let status = NodeStatus {
            clock_fault: clock_fault.into(),
            at_unix_ms,
            ..NodeStatus::default()
        };
        ClockProblem::find(&status, UNIX_EPOCH + Duration::from_secs(10_000))
    }

    #[test]
    fn a_fault_of_the_node_is_named_before_a_difference() {
        let boot = found(ClockFault::CLOCK_FAULT_BOOT_TIME, 1);
        assert_eq!(boot, Some(ClockProblem::NodeBootClock));
        let wall = found(ClockFault::CLOCK_FAULT_WALL_TIME, 1);
        assert_eq!(wall, Some(ClockProblem::NodeWallClock));
    }

    #[test]
    fn only_a_large_difference_counts_and_an_older_node_sends_no_time() {
        let none = ClockFault::CLOCK_FAULT_UNSPECIFIED;
        for at in [0, -1, i64::MIN, 9_700_000, 10_300_000] {
            assert_eq!(found(none, at), None, "{at}");
        }
        for at in [9_699_000, 10_301_000] {
            assert_eq!(found(none, at), Some(ClockProblem::Difference(301)));
        }
        let far = found(none, i64::MAX);
        assert_eq!(far, Some(ClockProblem::Difference(u32::MAX)));
    }
}
