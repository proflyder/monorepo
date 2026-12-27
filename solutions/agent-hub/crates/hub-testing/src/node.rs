use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hub_policy::{
    AuditEvent, AuditSink, AuditUnavailable, Grant, GrantKey, GrantStore, Policy, PolicyQuery, Term,
};
use hub_protocol::channel::{DenyCode, GrantAction, Role};
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::port::BootTime;

use crate::lock;

#[derive(Debug, Default)]
pub struct MemoryGrants(Mutex<HashMap<GrantKey, Grant>>);

impl MemoryGrants {
    fn remove_where(&self, matches: impl Fn(&Grant) -> bool) -> usize {
        let mut grants = lock(&self.0);
        let before = grants.len();
        grants.retain(|_, grant| !matches(grant));
        before - grants.len()
    }
}

impl GrantStore for MemoryGrants {
    fn put(&self, grant: Grant) {
        lock(&self.0).insert(grant.key.clone(), grant);
    }

    fn active(&self, key: &GrantKey, now: BootTime) -> Option<Grant> {
        lock(&self.0)
            .get(key)
            .filter(|grant| grant.is_active(now))
            .cloned()
    }

    fn list(&self, now: BootTime) -> Vec<Grant> {
        lock(&self.0)
            .values()
            .filter(|grant| grant.is_active(now))
            .cloned()
            .collect()
    }

    fn close(&self, key: &GrantKey) -> bool {
        lock(&self.0).remove(key).is_some()
    }

    fn close_client(&self, client: &ClientId) -> usize {
        self.remove_where(|grant| grant.depends_on(client))
    }

    fn close_all(&self) -> usize {
        self.remove_where(|_| true)
    }
}

#[derive(Clone, Debug)]
pub struct StaticPolicy {
    pub revision: u64,
    pub limits: HashMap<(Role, AppId), Duration>,
}

impl Policy for StaticPolicy {
    fn revision(&self) -> u64 {
        self.revision
    }

    fn longest_term(&self, role: Role, app: &AppId) -> Option<Term> {
        let limit = self.limits.get(&(role, app.clone())).copied();
        limit.map(Term::Timed)
    }

    fn check(&self, query: &PolicyQuery) -> Result<(), DenyCode> {
        if query.approver != Role::ROLE_OWNER {
            return Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN);
        }
        let app = match (query.action, &query.app) {
            (GrantAction::GRANT_ACTION_CLOSE, _)
            | (GrantAction::GRANT_ACTION_REVOKE_CLIENT, None) => return Ok(()),
            (GrantAction::GRANT_ACTION_OPEN | GrantAction::GRANT_ACTION_RENEW, Some(app)) => app,
            _ => return Err(DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        };
        let limit = self
            .limits
            .get(&(query.target, app.clone()))
            .ok_or(DenyCode::DENY_CODE_APP_UNKNOWN)?;
        match query.term {
            Term::Timed(wanted) if !wanted.is_zero() && wanted <= *limit => Ok(()),
            _ => Err(DenyCode::DENY_CODE_DURATION_NOT_ALLOWED),
        }
    }
}

#[derive(Debug, Default)]
pub struct MemoryAudit {
    events: Mutex<Vec<AuditEvent>>,
    broken: AtomicBool,
}

impl MemoryAudit {
    #[must_use]
    pub fn events(&self) -> Vec<AuditEvent> {
        lock(&self.events).clone()
    }

    pub fn fail(&self, broken: bool) {
        self.broken.store(broken, Ordering::SeqCst);
    }
}

impl AuditSink for MemoryAudit {
    fn record(&self, event: AuditEvent) -> Result<(), AuditUnavailable> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(AuditUnavailable);
        }
        lock(&self.events).push(event);
        Ok(())
    }
}
