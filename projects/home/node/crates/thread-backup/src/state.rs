use std::path::Path;

use anyhow::Context;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use node_release::system::replace_file;
use serde::{Deserialize, Serialize};

const LATE_SECONDS: i64 = 3 * 24 * 60 * 60;
const REMEMBER_SECONDS: i64 = 7 * 24 * 60 * 60;
const RETRY_SECONDS: i64 = 30 * 60;

#[must_use]
pub fn day(seconds: i64) -> String {
    Timestamp::from_second(seconds)
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .to_zoned(TimeZone::UTC)
        .date()
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    pub day: String,
    pub bytes: u64,
    pub sha256: String,
    pub threads: usize,
    pub missing: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub day: String,
    pub at: i64,
    pub copy: Built,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Foreign {
    pub day: String,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub at: i64,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub since: Option<i64>,
    pub built: Option<Built>,
    pub sent: Option<Sent>,
    pub foreign: Option<Foreign>,
    pub failure: Option<Failure>,
}

impl State {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(text) => serde_json::from_slice(&text)
                .with_context(|| format!("{} is damaged: delete it", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).context("cannot read the state of the copies"),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        replace_file(path, &text, 0o600, |_| Ok(())).context("cannot write the state of the copies")
    }

    #[must_use]
    pub fn is_settled(&self, day: &str) -> bool {
        self.sent.as_ref().is_some_and(|sent| sent.day == day)
            || self
                .foreign
                .as_ref()
                .is_some_and(|foreign| foreign.day == day)
    }

    #[must_use]
    pub fn is_due(&self, now: i64) -> bool {
        let waits = self.failure.as_ref().is_some_and(|failure| {
            (failure.at..failure.at.saturating_add(RETRY_SECONDS)).contains(&now)
        });
        !waits && !self.is_settled(&day(now))
    }

    #[must_use]
    pub fn complaints(&self, now: i64) -> Vec<String> {
        let mut complaints = Vec::new();
        if let Some(failure) = &self.failure {
            complaints.push(format!("the last attempt failed: {}", failure.reason));
        }
        let last = self.sent.as_ref().map(|sent| sent.at).or(self.since);
        if last.is_some_and(|last| now.saturating_sub(last) > LATE_SECONDS) {
            complaints.push("no copy reached the server for more than 3 days".to_owned());
        }
        if let Some(foreign) = &self.foreign
            && now.saturating_sub(foreign.at) < REMEMBER_SECONDS
        {
            complaints.push(format!(
                "on {} the server already had a copy that this computer did not send: if you did not reinstall the node that day, somebody else has the sender key",
                foreign.day
            ));
        }
        complaints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: i64 = 1_772_366_400;
    const DAY: i64 = 86_400;

    fn sent(at: i64) -> State {
        let copy = Built {
            day: day(at),
            bytes: 1,
            sha256: String::new(),
            threads: 1,
            missing: 0,
        };
        State {
            sent: Some(Sent {
                day: day(at),
                at,
                copy,
            }),
            ..State::default()
        }
    }

    #[test]
    fn one_copy_a_day_and_a_missed_day_at_the_next_moment() {
        assert_eq!(day(NOON), "2026-03-01");
        assert!(State::default().is_due(NOON));
        assert!(!sent(NOON).is_due(NOON + DAY / 3));
        assert!(sent(NOON).is_due(NOON + DAY / 2));
        assert!(sent(NOON).is_due(NOON + 9 * DAY));
    }

    #[test]
    fn a_failure_waits_half_an_hour_and_a_wrong_clock_does_not_block() {
        let failed = |at| State {
            failure: Some(Failure {
                at,
                reason: "offline".to_owned(),
            }),
            ..State::default()
        };
        assert!(!failed(NOON).is_due(NOON + RETRY_SECONDS - 1));
        assert!(failed(NOON).is_due(NOON + RETRY_SECONDS));
        assert!(failed(NOON + DAY).is_due(NOON));
        assert!(failed(NOON).complaints(NOON)[0].contains("offline"));
    }

    #[test]
    fn silence_is_reported() {
        assert!(State::default().complaints(NOON).is_empty());
        assert!(sent(NOON).complaints(NOON + 3 * DAY).is_empty());
        assert_eq!(sent(NOON).complaints(NOON + 3 * DAY + 1).len(), 1);
        let never = State {
            since: Some(NOON),
            ..State::default()
        };
        assert_eq!(never.complaints(NOON + 4 * DAY).len(), 1);
    }
}
