pub mod challenge;
pub mod grants;
pub mod limits;
pub mod rules;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use hub_protocol::channel::{AuditAction, DenyCode, GrantAction, Role};
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::port::BootTime;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GrantKey {
    pub client: ClientId,
    pub app: AppId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Term {
    Timed(Duration),
    UntilRevoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    At(BootTime),
    Revocation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub key: GrantKey,
    pub role: Role,
    pub opened_at: SystemTime,
    pub end: End,
    pub approved_by: ClientId,
}

impl Grant {
    #[must_use]
    pub fn depends_on(&self, client: &ClientId) -> bool {
        self.key.client == *client || self.approved_by == *client
    }

    #[must_use]
    pub fn is_active(&self, now: BootTime) -> bool {
        self.lasts_until_revoked() || self.remaining(now).is_some()
    }

    #[must_use]
    pub fn lasts_until_revoked(&self) -> bool {
        self.end == End::Revocation
    }

    #[must_use]
    pub fn remaining(&self, now: BootTime) -> Option<Duration> {
        let End::At(deadline) = self.end else {
            return None;
        };
        let remaining = deadline.saturating_since(now);
        (!remaining.is_zero()).then_some(remaining)
    }
}

pub trait GrantStore: Send + Sync + 'static {
    fn put(&self, grant: Grant);

    fn active(&self, key: &GrantKey, now: BootTime) -> Option<Grant>;

    fn list(&self, now: BootTime) -> Vec<Grant>;

    fn close(&self, key: &GrantKey) -> bool;

    fn close_client(&self, client: &ClientId) -> usize;

    fn close_all(&self) -> usize;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyQuery {
    pub approver: Role,
    pub target: Role,
    pub action: GrantAction,
    pub app: Option<AppId>,
    pub term: Term,
}

pub trait Policy: Send + Sync + 'static {
    fn revision(&self) -> u64;

    fn longest_term(&self, role: Role, app: &AppId) -> Option<Term>;

    fn check(&self, query: &PolicyQuery) -> Result<(), DenyCode>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    pub at: SystemTime,
    pub client: Option<ClientId>,
    pub app: Option<AppId>,
    pub action: AuditAction,
    pub outcome: Result<(), DenyCode>,
    pub duration: Option<Duration>,
    pub evidence: Option<Vec<u8>>,
    pub client_name: Option<String>,
    pub target: Option<ClientId>,
    pub usage: Option<Usage>,
    pub repeated: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub streams: u64,
    pub to_app_bytes: u64,
    pub from_app_bytes: u64,
}

impl AuditEvent {
    #[must_use]
    pub const fn new(at: SystemTime, action: AuditAction, outcome: Result<(), DenyCode>) -> Self {
        Self {
            at,
            client: None,
            app: None,
            action,
            outcome,
            duration: None,
            evidence: None,
            client_name: None,
            target: None,
            usage: None,
            repeated: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the audit log cannot be written")]
pub struct AuditUnavailable;

pub trait AuditSink: Send + Sync + 'static {
    fn record(&self, event: AuditEvent) -> Result<(), AuditUnavailable>;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_ends_exactly_at_its_deadline() {
        let deadline = BootTime::since_boot(Duration::from_secs(10));
        let client = ClientId::parse(&"a".repeat(32)).expect("client");
        let grant = Grant {
            approved_by: client.clone(),
            key: GrantKey {
                client,
                app: AppId::parse("terminal").expect("app"),
            },
            role: Role::ROLE_OWNER,
            opened_at: SystemTime::UNIX_EPOCH,
            end: End::At(deadline),
        };
        let before = BootTime::since_boot(Duration::from_secs(9));
        assert_eq!(grant.remaining(before), Some(Duration::from_secs(1)));
        assert_eq!(grant.remaining(deadline), None);
        assert_eq!(
            grant.remaining(deadline.saturating_add(Duration::from_secs(1))),
            None
        );
        let lasting = Grant {
            end: End::Revocation,
            ..grant
        };
        assert!(lasting.is_active(deadline));
        assert_eq!(lasting.remaining(before), None);
    }
}
