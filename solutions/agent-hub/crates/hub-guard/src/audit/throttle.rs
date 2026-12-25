use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Mutex;
use std::time::Duration;

use hub_policy::AuditEvent;
use hub_protocol::channel::{AuditAction, DenyCode};
use hub_protocol::key::ClientId;
use hub_protocol::port::BootTime;

use crate::lock;

const WINDOW: Duration = Duration::from_secs(60);
const MAX_KINDS: usize = 1024;

type Kind = (Option<ClientId>, AuditAction, Option<DenyCode>);

struct Window {
    ends: BootTime,
    suppressed: u32,
    last: AuditEvent,
}

#[derive(Default)]
pub struct Throttle(Mutex<HashMap<Kind, Window>>);

impl Throttle {
    pub fn admit(&self, event: &AuditEvent, now: BootTime) -> bool {
        let kind = (event.client.clone(), event.action, event.outcome.err());
        let mut windows = lock(&self.0);
        let full = windows.len() >= MAX_KINDS;
        let admitted = match windows.entry(kind) {
            Entry::Occupied(mut entry) => {
                let window = entry.get_mut();
                window.suppressed = window.suppressed.saturating_add(1);
                window.last = event.clone();
                false
            }
            Entry::Vacant(_) if full => false,
            Entry::Vacant(entry) => {
                entry.insert(Window {
                    ends: now.saturating_add(WINDOW),
                    suppressed: 0,
                    last: event.clone(),
                });
                true
            }
        };
        drop(windows);
        admitted
    }

    pub fn take_ended(&self, now: BootTime) -> Vec<AuditEvent> {
        lock(&self.0)
            .extract_if(|_, window| window.ends <= now)
            .filter(|(_, window)| window.suppressed > 0)
            .map(|(_, window)| AuditEvent {
                repeated: window.suppressed,
                ..window.last
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn refusal(code: DenyCode) -> AuditEvent {
        AuditEvent::new(
            SystemTime::UNIX_EPOCH,
            AuditAction::AUDIT_ACTION_OPEN_APP,
            Err(code),
        )
    }

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    #[test]
    fn equal_refusals_become_one_record_with_a_count() {
        let throttle = Throttle::default();
        let refused = refusal(DenyCode::DENY_CODE_NO_GRANT);
        assert!(throttle.admit(&refused, at(0)));
        assert!(!throttle.admit(&refused, at(1)));
        assert!(!throttle.admit(&refused, at(2)));
        assert!(throttle.admit(&refusal(DenyCode::DENY_CODE_LOCKED), at(2)));
        assert!(throttle.take_ended(at(59)).is_empty());
        let ended = throttle.take_ended(at(62));
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].repeated, 2);
        assert!(throttle.admit(&refused, at(63)));
    }
}
