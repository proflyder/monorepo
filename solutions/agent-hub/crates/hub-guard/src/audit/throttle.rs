use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Mutex;
use std::time::Duration;

use hub_policy::AuditEvent;
use hub_policy::limits::RateLimit;
use hub_protocol::channel::{AuditAction, DenyCode};
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::port::BootTime;

use crate::lock;

const FIRST_WINDOW: Duration = Duration::from_mins(1);
const LONGEST_WINDOW: Duration = Duration::from_hours(1);
const RECORD_EVERY: Duration = Duration::from_mins(5);
const RECORD_BURST: u32 = 128;
const MAX_KINDS: usize = 1024;

pub type Source = Option<ClientId>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Kind {
    source: Source,
    action: AuditAction,
    refused: Option<DenyCode>,
    app: Option<AppId>,
}

impl Kind {
    fn of(source: Source, event: &AuditEvent) -> Self {
        let refused = event.outcome.err();
        Self {
            source,
            action: event.action,
            app: event.app.clone().filter(|_| refused.is_none()),
            refused,
        }
    }
}

struct Window {
    length: Duration,
    ends: BootTime,
    suppressed: u32,
    last: AuditEvent,
}

impl Window {
    fn new(event: AuditEvent, now: BootTime) -> Self {
        Self {
            length: FIRST_WINDOW,
            ends: now.saturating_add(FIRST_WINDOW),
            suppressed: 0,
            last: event,
        }
    }

    fn count(&mut self, event: &AuditEvent) {
        self.suppressed = self.suppressed.saturating_add(1);
        self.last = event.clone();
    }

    fn close(&mut self, now: BootTime) -> AuditEvent {
        self.length = (self.length * 2).min(LONGEST_WINDOW);
        self.ends = now.saturating_add(self.length);
        AuditEvent {
            repeated: std::mem::take(&mut self.suppressed),
            ..self.last.clone()
        }
    }
}

pub struct Throttle {
    windows: Mutex<HashMap<Kind, Window>>,
    records: RateLimit<Source>,
}

impl Default for Throttle {
    fn default() -> Self {
        Self {
            windows: Mutex::default(),
            records: RateLimit::one_every(RECORD_EVERY, RECORD_BURST),
        }
    }
}

impl Throttle {
    pub fn admit(&self, source: &Source, event: &AuditEvent, now: BootTime) -> bool {
        let mut windows = lock(&self.windows);
        let full = windows.len() >= MAX_KINDS;
        match windows.entry(Kind::of(source.clone(), event)) {
            Entry::Occupied(mut entry) => {
                entry.get_mut().count(event);
                false
            }
            Entry::Vacant(_) if full => false,
            Entry::Vacant(entry) => {
                let window = entry.insert(Window::new(event.clone(), now));
                let admitted = self.records.allow(source, now);
                if !admitted {
                    window.count(event);
                }
                admitted
            }
        }
    }

    pub fn allow(&self, source: &Source, now: BootTime) -> bool {
        self.records.allow(source, now)
    }

    pub fn begin(&self, source: Source, event: &AuditEvent, now: BootTime) {
        let mut windows = lock(&self.windows);
        if windows.len() < MAX_KINDS {
            windows.insert(Kind::of(source, event), Window::new(event.clone(), now));
        }
    }

    pub fn take_ended(&self, now: BootTime) -> Vec<AuditEvent> {
        let mut windows = lock(&self.windows);
        windows.retain(|_, window| window.ends > now || window.suppressed > 0);
        windows
            .iter_mut()
            .filter(|(kind, window)| window.ends <= now && self.records.allow(&kind.source, now))
            .map(|(_, window)| window.close(now))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use hub_protocol::channel::AuditAction as Action;

    use super::*;

    const DAY: u64 = 24 * 3600;

    fn event(action: Action, outcome: Result<(), DenyCode>) -> AuditEvent {
        AuditEvent::new(SystemTime::UNIX_EPOCH, action, outcome)
    }

    fn refusal(code: DenyCode) -> AuditEvent {
        event(Action::AUDIT_ACTION_OPEN_APP, Err(code))
    }

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    #[test]
    fn equal_events_become_one_record_with_a_count() {
        let throttle = Throttle::default();
        let refused = refusal(DenyCode::DENY_CODE_NO_GRANT);
        assert!(throttle.admit(&None, &refused, at(0)));
        assert!(!throttle.admit(&None, &refused, at(1)));
        assert!(!throttle.admit(&None, &refused, at(2)));
        let other = refusal(DenyCode::DENY_CODE_LOCKED);
        assert!(throttle.admit(&None, &other, at(2)));
        assert!(throttle.take_ended(at(59)).is_empty());
        let ended = throttle.take_ended(at(62));
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].repeated, 2);
        assert!(!throttle.admit(&None, &refused, at(63)));
        assert!(throttle.take_ended(at(181)).is_empty());
        assert_eq!(throttle.take_ended(at(182))[0].repeated, 1);
        assert!(throttle.take_ended(at(182 + 240)).is_empty());
        assert!(throttle.admit(&None, &refused, at(182 + 241)));
    }

    #[test]
    fn an_event_that_was_written_opens_the_window_for_its_repetitions() {
        let throttle = Throttle::default();
        let lock = event(Action::AUDIT_ACTION_LOCK, Ok(()));
        throttle.begin(None, &lock, at(0));
        assert!(!throttle.admit(&None, &lock, at(1)));
        assert_eq!(throttle.take_ended(at(60))[0].repeated, 1);
    }

    #[test]
    fn one_source_writes_a_limited_number_of_records_whatever_it_sends() {
        let throttle = Throttle::default();
        let events = [
            event(Action::AUDIT_ACTION_LOCK, Ok(())),
            event(Action::AUDIT_ACTION_TASK, Ok(())),
            refusal(DenyCode::DENY_CODE_NO_GRANT),
            refusal(DenyCode::DENY_CODE_APP_UNKNOWN),
            refusal(DenyCode::DENY_CODE_LOCKED),
        ];
        let mut written = 0;
        for minute in 0..30 * DAY / 60 {
            let now = at(minute * 60);
            written += throttle.take_ended(now).len();
            if minute % 3 != 2 {
                written += events
                    .iter()
                    .filter(|event| throttle.admit(&None, event, now))
                    .count();
            }
        }
        let limit = u64::from(RECORD_BURST) + 30 * DAY / RECORD_EVERY.as_secs();
        assert!(u64::try_from(written).expect("count") <= limit, "{written}");
        let other = ClientId::parse(&"a".repeat(32)).ok();
        assert!(throttle.admit(&other, &events[0], at(30 * DAY)));
    }
}
