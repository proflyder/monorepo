use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hub_policy::{AuditEvent, Grant, GrantKey, GrantStore as _, Policy as _, Term};
use hub_protocol::channel::{
    AuditAction, CloseGrant, CloseGrantResult, DenyCode, LockResult, Role,
};
use hub_protocol::key::{AppId, ClientId};
use tokio_util::sync::CancellationToken;

use super::streams::Counters;
use super::{Access, Refusal, Registration};
use crate::config::{ConfigError, NodeConfig};
use crate::lock;
use crate::state::Client;
use crate::whole_seconds;

pub type TaskGrants = BTreeMap<AppId, BTreeSet<ClientId>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskWeight {
    Starts,
    Light,
}

pub struct StreamLease {
    access: Arc<Access>,
    client: Client,
    grant: GrantKey,
    token: CancellationToken,
    counters: Arc<Counters>,
}

impl StreamLease {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.token.is_cancelled()
            && self
                .access
                .grants
                .is_active(&self.grant, self.access.clock.boot_time())
    }

    #[must_use]
    pub const fn app(&self) -> &AppId {
        &self.grant.app
    }

    #[must_use]
    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    pub fn opened(&self) -> Result<u32, Refusal> {
        let access = &self.access;
        let mut event = access.event(AuditAction::AUDIT_ACTION_OPEN_APP, Some(&self.client));
        event.app = Some(self.grant.app.clone());
        access.app_health.answered(&self.grant.app, true);
        access.recorder.repeatable(&Some(self.client.id()), event)?;
        self.counters.opened();
        let remaining = access
            .grants
            .active(&self.grant, access.clock.boot_time())
            .and_then(|grant| grant.remaining(access.clock.boot_time()))
            .filter(|_| !self.token.is_cancelled())
            .ok_or(DenyCode::DENY_CODE_NO_GRANT)?;
        Ok(whole_seconds(remaining))
    }

    pub fn unavailable(&self) -> Refusal {
        self.access.app_health.answered(&self.grant.app, false);
        self.access.refuse_app(
            &self.client,
            &self.grant.app,
            DenyCode::DENY_CODE_APP_UNAVAILABLE,
        )
    }
}

impl Access {
    pub fn lease(
        self: &Arc<Self>,
        client: &Client,
        connection: &Registration,
        app: &str,
    ) -> Result<StreamLease, Refusal> {
        let app = AppId::parse(app).map_err(|_| DenyCode::DENY_CODE_APP_UNKNOWN)?;
        self.try_lease(client, connection, &app)
            .map_err(|code| self.refuse_app(client, &app, code))
    }

    fn try_lease(
        self: &Arc<Self>,
        client: &Client,
        connection: &Registration,
        app: &AppId,
    ) -> Result<StreamLease, DenyCode> {
        if !matches!(client.role, Role::ROLE_OWNER | Role::ROLE_VIEWER) {
            return Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN);
        }
        if self.node_lock.is_locked() {
            return Err(DenyCode::DENY_CODE_LOCKED);
        }
        if !self.may_use(client, app) {
            return Err(DenyCode::DENY_CODE_APP_UNKNOWN);
        }
        let grant = GrantKey {
            client: client.id(),
            app: app.clone(),
        };
        let counters = self
            .connections
            .attach(connection.id, &grant)
            .map_err(|_| DenyCode::DENY_CODE_LIMIT_REACHED)?;
        if !self.grants.is_active(&grant, self.clock.boot_time()) {
            self.connections.detach(connection.id);
            return Err(DenyCode::DENY_CODE_NO_GRANT);
        }
        Ok(StreamLease {
            access: self.clone(),
            client: client.clone(),
            grant,
            token: connection.token.clone(),
            counters,
        })
    }

    pub fn close_own(
        &self,
        client: &Client,
        request: &CloseGrant,
    ) -> Result<CloseGrantResult, Refusal> {
        let app = AppId::parse(&request.app_id).map_err(|_| DenyCode::DENY_CODE_APP_UNKNOWN)?;
        let transition = lock(&self.transition);
        let closed = self.grants.take(&GrantKey {
            client: client.id(),
            app,
        });
        let was_open = closed.is_some();
        let ended = self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        drop(transition);
        ended?;
        Ok(CloseGrantResult {
            was_open,
            ..CloseGrantResult::default()
        })
    }

    pub fn close_locally(&self, client: &ClientId, app: &AppId) -> Result<bool, Refusal> {
        let transition = lock(&self.transition);
        let closed = self.grants.take(&GrantKey {
            client: client.clone(),
            app: app.clone(),
        });
        let was_open = closed.is_some();
        let ended = self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        drop(transition);
        ended?;
        Ok(was_open)
    }

    pub fn lock(&self, by: Option<&Client>) -> Result<LockResult, Refusal> {
        let transition = lock(&self.transition);
        let was_locked = self.node_lock.is_locked();
        let stored = self.node_lock.engage();
        self.challenges.clear();
        self.desk.cancel();
        let closed = self.grants.take_where(|_| true);
        let closed_grants = u32::try_from(closed.len()).unwrap_or(u32::MAX);
        let ended = self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        let mut event = self.event(AuditAction::AUDIT_ACTION_LOCK, by);
        if let Err(error) = &stored {
            tracing::error!(%error, "the node is locked, but only until a restart");
            event.outcome = Err(DenyCode::DENY_CODE_INTERNAL);
        }
        let source = by.map(Client::id);
        if was_locked {
            self.recorder.refusal(&source, event);
        } else {
            self.recorder.change(source, event);
        }
        drop(transition);
        stored.map_err(|_| DenyCode::DENY_CODE_INTERNAL)?;
        ended?;
        Ok(LockResult {
            closed_grants,
            ..LockResult::default()
        })
    }

    pub fn unlock(&self) -> Result<(), Refusal> {
        let transition = lock(&self.transition);
        self.standing.store_pending().map_err(|error| {
            tracing::error!(%error, "closed grants are not removed from the disk, the node stays locked");
            DenyCode::DENY_CODE_INTERNAL
        })?;
        self.recorder
            .require(self.event(AuditAction::AUDIT_ACTION_UNLOCK, None))?;
        let released = self.node_lock.release();
        drop(transition);
        released.map_err(|error| {
            tracing::error!(%error, "the node stays locked");
            DenyCode::DENY_CODE_INTERNAL.into()
        })
    }

    pub fn apply_config(&self, read: Result<NodeConfig, ConfigError>) {
        let transition = lock(&self.transition);
        let before = self.config.current();
        let changed = match read {
            Ok(config) => self.config.replace(config),
            Err(error) => {
                let changed = self.config.invalidate();
                if changed {
                    tracing::error!(%error, "the configuration is not usable, all access is closed");
                }
                changed
            }
        };
        if changed {
            let after = self.config.current();
            let valid = self.config.is_valid();
            let now = self.clock.boot_time();
            let ended = self.grants.take_where(|grant| {
                let app = &grant.key.app;
                let longest = after.rules.longest_term(grant.role, app);
                if grant.lasts_until_revoked() {
                    return valid && longest != Some(Term::UntilRevoked);
                }
                let same_app = match (before.apps.get(app), after.apps.get(app)) {
                    (Some(before), Some(after)) => {
                        before.endpoint == after.endpoint && before.adapter == after.adapter
                    }
                    _ => false,
                };
                let within = grant.remaining(now).is_some_and(
                    |left| matches!(longest, Some(Term::Timed(longest)) if left <= longest),
                );
                !(same_app && within)
            });
            tracing::info!(
                closed_grants = ended.len(),
                valid,
                "the configuration changed"
            );
            let _pending = self.end_grants(ended, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        }
        drop(transition);
    }

    pub fn task_grant(&self, client: &Client) -> Result<AppId, DenyCode> {
        if client.role != Role::ROLE_ASSISTANT {
            return Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN);
        }
        if self.node_lock.is_locked() {
            return Err(DenyCode::DENY_CODE_LOCKED);
        }
        let now = self.clock.boot_time();
        client
            .apps
            .iter()
            .filter(|app| self.config.longest_term(client.role, app).is_some())
            .find(|app| {
                let key = GrantKey {
                    client: client.id(),
                    app: (*app).clone(),
                };
                self.grants.is_active(&key, now)
            })
            .cloned()
            .ok_or(DenyCode::DENY_CODE_NO_GRANT)
    }

    pub fn record_task(
        &self,
        client: &Client,
        app: Option<&AppId>,
        outcome: Result<(), DenyCode>,
        weight: TaskWeight,
    ) -> Result<(), DenyCode> {
        let event = AuditEvent {
            app: app.cloned(),
            outcome,
            ..self.event(AuditAction::AUDIT_ACTION_TASK, Some(client))
        };
        let source = Some(client.id());
        if outcome.is_ok() && weight == TaskWeight::Starts {
            return self.recorder.limited(&source, event);
        }
        self.recorder.refusal(&source, event);
        Ok(())
    }

    pub(super) fn may_use(&self, client: &Client, app: &AppId) -> bool {
        client.apps.contains(app) && self.config.longest_term(client.role, app).is_some()
    }

    pub(super) fn end_grants(
        &self,
        grants: impl IntoIterator<Item = Grant>,
        action: AuditAction,
    ) -> Result<(), DenyCode> {
        let mut standing = Vec::new();
        for grant in grants {
            if grant.lasts_until_revoked() {
                standing.push(grant.key.clone());
            }
            let usage = self.connections.end_grant(&grant.key);
            self.recorder.note(AuditEvent {
                client_name: self.name_of(&grant.key.client),
                client: Some(grant.key.client),
                app: Some(grant.key.app),
                usage: Some(usage),
                ..self.event(action, None)
            });
        }
        self.announce_task_grants();
        self.standing.forget(&standing).map_err(|error| {
            tracing::error!(%error, "a grant is closed, but not removed from the disk yet");
            DenyCode::DENY_CODE_INTERNAL
        })
    }

    pub(super) fn announce_task_grants(&self) {
        self.task_grants.send_if_modified(|announced| {
            let mut current = TaskGrants::new();
            let assistants = self
                .grants
                .list(self.clock.boot_time())
                .into_iter()
                .filter(|grant| grant.role == Role::ROLE_ASSISTANT);
            for grant in assistants {
                let clients = current.entry(grant.key.app).or_default();
                clients.insert(grant.key.client);
            }
            let changed = *announced != current;
            *announced = current;
            changed
        });
    }

    fn refuse_app(&self, client: &Client, app: &AppId, code: DenyCode) -> Refusal {
        let event = AuditEvent {
            app: Some(app.clone()),
            outcome: Err(code),
            ..self.event(AuditAction::AUDIT_ACTION_OPEN_APP, Some(client))
        };
        self.recorder.refusal(&Some(client.id()), event);
        code.into()
    }
}
