use std::time::{Duration, SystemTime};

use hub_protocol::channel::{AuditAction, DenyCode, GrantAction, Role};
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::port::BootTime;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GrantKey {
    pub client: ClientId,
    pub app: AppId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub key: GrantKey,
    pub role: Role,
    pub opened_at: SystemTime,
    pub deadline: BootTime,
}

impl Grant {
    #[must_use]
    pub fn remaining(&self, now: BootTime) -> Option<Duration> {
        let remaining = self.deadline.saturating_since(now);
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
    pub duration: Duration,
}

pub trait Policy: Send + Sync + 'static {
    fn revision(&self) -> u64;

    fn max_duration(&self, role: Role, app: &AppId) -> Option<Duration>;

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the audit log cannot be written")]
pub struct AuditUnavailable;

pub trait AuditSink: Send + Sync + 'static {
    fn record(&self, event: AuditEvent) -> Result<(), AuditUnavailable>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_ends_exactly_at_its_deadline() {
        let deadline = BootTime::since_boot(Duration::from_secs(10));
        let client = ClientId::parse(&"a".repeat(32)).expect("client");
        let grant = Grant {
            key: GrantKey {
                client,
                app: AppId::parse("terminal").expect("app"),
            },
            role: Role::ROLE_OWNER,
            opened_at: SystemTime::UNIX_EPOCH,
            deadline,
        };
        let before = BootTime::since_boot(Duration::from_secs(9));
        assert_eq!(grant.remaining(before), Some(Duration::from_secs(1)));
        assert_eq!(grant.remaining(deadline), None);
        assert_eq!(
            grant.remaining(deadline.saturating_add(Duration::from_secs(1))),
            None
        );
    }
}
