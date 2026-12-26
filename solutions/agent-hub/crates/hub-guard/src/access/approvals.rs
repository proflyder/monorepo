use std::time::Duration;

use buffa::Message as _;
use hub_identity::approval::{self, ApprovalError};
use hub_identity::entropy::random;
use hub_policy::challenge::{Asker, CHALLENGE_TTL};
use hub_policy::{
    AuditEvent, End, Grant, GrantKey, GrantStore as _, Policy as _, PolicyQuery, Term,
};
use hub_protocol::channel::{
    ApprovalAccepted, AuditAction, Challenge, ChallengeRequest, DenyCode, GrantAction,
    SignedEnvelope,
};
use hub_protocol::contract::EXPORTER_BYTES;
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::statement::GrantTerms;

use super::{Access, Refusal};
use crate::state::{Client, RegistryError};
use crate::{lock, whole_seconds};

#[derive(Clone, Debug)]
pub struct Caller {
    pub client: Client,
    pub connection: u64,
    pub exporter: [u8; EXPORTER_BYTES],
}

impl Caller {
    fn asker(&self) -> Asker {
        Asker {
            client: self.client.id(),
            connection: self.connection,
        }
    }
}

struct Wish {
    action: GrantAction,
    target: Client,
    app: Option<AppId>,
    term: Term,
}

impl Access {
    pub fn challenge(
        &self,
        caller: &Caller,
        request: &ChallengeRequest,
    ) -> Result<Challenge, Refusal> {
        let action = request.action.as_known().unwrap_or_default();
        let mut event = self.event(audit_action(action), Some(&caller.client));
        event.target = ClientId::parse(&request.target_client_id).ok();
        event.app = AppId::parse(&request.app_id).ok();
        event.duration = Some(Duration::from_secs(u64::from(request.duration_s)));
        self.try_challenge(caller, action, request)
            .map_err(|refusal| self.refuse(event, refusal))
    }

    fn try_challenge(
        &self,
        caller: &Caller,
        action: GrantAction,
        request: &ChallengeRequest,
    ) -> Result<Challenge, Refusal> {
        let now = self.clock.boot_time();
        self.lockout
            .check(&caller.client.id(), now)
            .map_err(|blocked| Refusal::later(DenyCode::DENY_CODE_RATE_LIMITED, blocked.0))?;
        let wish = self.wish(action, request)?;
        self.check(&caller.client, &wish)?;
        let nonce = random(&*self.entropy).map_err(|_| DenyCode::DENY_CODE_INTERNAL)?;
        let statement = GrantTerms {
            node: self.node_id.clone(),
            client: caller.client.id(),
            target_key: wish.target.channel.digest(),
            app: wish.app,
            role: wish.target.role,
            action,
            duration_s: request.duration_s,
            until_revoked: request.until_revoked,
            nonce,
            tls_exporter: caller.exporter,
            policy_revision: self.config.revision(),
        }
        .encode()
        .map_err(|_| DenyCode::DENY_CODE_PROTOCOL_VIOLATION)?;
        self.challenges
            .issue(caller.asker(), nonce, statement.clone(), now)
            .map_err(|_| Refusal::later(DenyCode::DENY_CODE_LIMIT_REACHED, CHALLENGE_TTL))?;
        Ok(Challenge {
            statement,
            expires_in_s: whole_seconds(CHALLENGE_TTL),
            ..Challenge::default()
        })
    }

    fn wish(&self, action: GrantAction, request: &ChallengeRequest) -> Result<Wish, DenyCode> {
        let target = ClientId::parse(&request.target_client_id)
            .ok()
            .and_then(|id| self.clients.get(&id))
            .ok_or(DenyCode::DENY_CODE_CLIENT_UNKNOWN)?;
        let app = match request.app_id.as_str() {
            "" => None,
            text => Some(AppId::parse(text).map_err(|_| DenyCode::DENY_CODE_APP_UNKNOWN)?),
        };
        Ok(Wish {
            action,
            target,
            app,
            term: term(request.duration_s, request.until_revoked),
        })
    }

    fn check(&self, approver: &Client, wish: &Wish) -> Result<(), DenyCode> {
        self.config.check(&PolicyQuery {
            approver: approver.role,
            target: wish.target.role,
            action: wish.action,
            app: wish.app.clone(),
            term: wish.term,
        })?;
        if !opens(wish.action) {
            return Ok(());
        }
        if self.node_lock.is_locked() {
            return Err(DenyCode::DENY_CODE_LOCKED);
        }
        let Some(app) = &wish.app else {
            return Err(DenyCode::DENY_CODE_PROTOCOL_VIOLATION);
        };
        if !self.may_use(&wish.target, app) {
            return Err(DenyCode::DENY_CODE_APP_UNKNOWN);
        }
        let key = GrantKey {
            client: wish.target.id(),
            app: app.clone(),
        };
        let renews = wish.action == GrantAction::GRANT_ACTION_RENEW;
        if renews && !self.grants.is_active(&key, self.clock.boot_time()) {
            return Err(DenyCode::DENY_CODE_NO_GRANT);
        }
        Ok(())
    }

    pub fn approve(
        &self,
        caller: &Caller,
        envelope: &SignedEnvelope,
    ) -> Result<ApprovalAccepted, Refusal> {
        let transition = lock(&self.transition);
        let mut event = self.event(AuditAction::AUDIT_ACTION_UNSPECIFIED, Some(&caller.client));
        let result = self.try_approve(caller, envelope, &mut event);
        drop(transition);
        result.map_err(|refusal| self.refuse(event, refusal))
    }

    fn try_approve(
        &self,
        caller: &Caller,
        envelope: &SignedEnvelope,
        event: &mut AuditEvent,
    ) -> Result<ApprovalAccepted, Refusal> {
        let approver = self.enrolled(&caller.client.id())?;
        let now = self.clock.boot_time();
        self.lockout
            .check(&approver.id(), now)
            .map_err(|blocked| Refusal::later(DenyCode::DENY_CODE_RATE_LIMITED, blocked.0))?;
        let terms = self
            .verified_terms(caller, &approver, envelope, event)
            .inspect_err(|_| self.lockout.failure(&approver.id(), now))?;
        self.lockout.forget(&approver.id());
        if terms.policy_revision != self.config.revision() {
            return Err(DenyCode::DENY_CODE_CHALLENGE_INVALID.into());
        }
        let target = self
            .clients
            .get(&terms.target())
            .filter(|target| target.role == terms.role)
            .ok_or(DenyCode::DENY_CODE_CLIENT_UNKNOWN)?;
        let wish = Wish {
            action: terms.action,
            target,
            app: terms.app,
            term: term(terms.duration_s, terms.until_revoked),
        };
        self.check(&approver, &wish)?;
        event.evidence = Some(envelope.encode_to_vec());
        self.carry_out(&approver.id(), wish, event, envelope)
    }

    fn verified_terms(
        &self,
        caller: &Caller,
        approver: &Client,
        envelope: &SignedEnvelope,
        event: &mut AuditEvent,
    ) -> Result<GrantTerms, DenyCode> {
        let claimed = GrantTerms::decode(&envelope.payload)
            .map_err(|_| DenyCode::DENY_CODE_CHALLENGE_INVALID)?;
        event.action = audit_action(claimed.action);
        event.target = Some(claimed.target());
        event.app.clone_from(&claimed.app);
        event.duration = Some(Duration::from_secs(u64::from(claimed.duration_s)));
        let issued = self
            .challenges
            .take(&caller.asker(), &claimed.nonce, self.clock.boot_time())
            .ok_or(DenyCode::DENY_CODE_CHALLENGE_INVALID)?;
        let key = approver
            .approval
            .as_ref()
            .ok_or(DenyCode::DENY_CODE_SIGNATURE_INVALID)?;
        let terms = approval::verify(envelope, &issued, key).map_err(|error| match error {
            ApprovalError::Payload => DenyCode::DENY_CODE_CHALLENGE_INVALID,
            _ => DenyCode::DENY_CODE_SIGNATURE_INVALID,
        })?;
        if terms.tls_exporter == caller.exporter {
            Ok(terms)
        } else {
            Err(DenyCode::DENY_CODE_CHALLENGE_INVALID)
        }
    }

    fn carry_out(
        &self,
        approver: &ClientId,
        wish: Wish,
        event: &AuditEvent,
        envelope: &SignedEnvelope,
    ) -> Result<ApprovalAccepted, Refusal> {
        let mut accepted = ApprovalAccepted {
            action: wish.action.into(),
            ..ApprovalAccepted::default()
        };
        match (wish.action, wish.app) {
            (GrantAction::GRANT_ACTION_REVOKE_CLIENT, None) => {
                self.revoke(&wish.target.id(), event.clone())?;
            }
            (GrantAction::GRANT_ACTION_CLOSE, Some(app)) => {
                let closed = self.grants.take(&GrantKey {
                    client: wish.target.id(),
                    app,
                });
                if closed.is_some() {
                    self.recorder.note(event.clone());
                } else {
                    self.recorder
                        .refusal(&Some(approver.clone()), event.clone());
                }
                self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT)?;
            }
            (GrantAction::GRANT_ACTION_OPEN | GrantAction::GRANT_ACTION_RENEW, Some(app)) => {
                self.recorder
                    .limited(&Some(approver.clone()), event.clone())?;
                let key = GrantKey {
                    client: wish.target.id(),
                    app,
                };
                let now = self.clock.boot_time();
                let running = self.grants.active(&key, now);
                let grant = Grant {
                    key,
                    role: wish.target.role,
                    opened_at: running
                        .map_or_else(|| self.clock.wall_time(), |grant| grant.opened_at),
                    end: match wish.term {
                        Term::Timed(duration) => End::At(now.saturating_add(duration)),
                        Term::UntilRevoked => End::Revocation,
                    },
                    approved_by: approver.clone(),
                };
                if grant.lasts_until_revoked() {
                    self.standing
                        .add(&grant, envelope.clone())
                        .map_err(|error| {
                            tracing::error!(%error, "a grant cannot be stored and stays closed");
                            DenyCode::DENY_CODE_INTERNAL
                        })?;
                }
                self.grants.put(grant.clone());
                self.announce_task_grants();
                accepted.grant = self.grant_message(&grant).into();
            }
            _ => return Err(DenyCode::DENY_CODE_PROTOCOL_VIOLATION.into()),
        }
        Ok(accepted)
    }

    pub fn revoke_locally(&self, client: &ClientId) -> Result<(), Refusal> {
        let transition = lock(&self.transition);
        let mut event = self.event(AuditAction::AUDIT_ACTION_REVOKE_CLIENT, None);
        event.target = Some(client.clone());
        let result = self.revoke(client, event);
        drop(transition);
        result
    }

    fn revoke(&self, client: &ClientId, mut event: AuditEvent) -> Result<(), Refusal> {
        let closed = self.grants.take_where(|grant| grant.depends_on(client));
        let ended = self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        let removed = self.clients.remove(client);
        self.connections.end_client(client);
        self.challenges.forget_client(client);
        self.lockout.forget(client);
        self.requests.forget(client);
        let result = match removed {
            Ok(()) => Ok(()),
            Err(RegistryError::Unknown) => Err(DenyCode::DENY_CODE_CLIENT_UNKNOWN),
            Err(error) => {
                tracing::error!(%error, "the client is revoked, but the list is not stored yet");
                Err(DenyCode::DENY_CODE_INTERNAL)
            }
        };
        event.outcome = result;
        self.recorder.note(event);
        result.and(ended).map_err(Refusal::from)
    }

    fn refuse(&self, event: AuditEvent, refusal: Refusal) -> Refusal {
        let event = AuditEvent {
            outcome: Err(refusal.code),
            evidence: None,
            ..event
        };
        self.recorder.refusal(&event.client.clone(), event);
        refusal
    }
}

const fn term(duration_s: u32, until_revoked: bool) -> Term {
    if until_revoked {
        Term::UntilRevoked
    } else {
        Term::Timed(Duration::from_secs(duration_s as u64))
    }
}

const fn opens(action: GrantAction) -> bool {
    matches!(
        action,
        GrantAction::GRANT_ACTION_OPEN | GrantAction::GRANT_ACTION_RENEW
    )
}

const fn audit_action(action: GrantAction) -> AuditAction {
    match action {
        GrantAction::GRANT_ACTION_OPEN => AuditAction::AUDIT_ACTION_OPEN_GRANT,
        GrantAction::GRANT_ACTION_RENEW => AuditAction::AUDIT_ACTION_RENEW_GRANT,
        GrantAction::GRANT_ACTION_CLOSE => AuditAction::AUDIT_ACTION_CLOSE_GRANT,
        GrantAction::GRANT_ACTION_REVOKE_CLIENT => AuditAction::AUDIT_ACTION_REVOKE_CLIENT,
        GrantAction::GRANT_ACTION_UNSPECIFIED => AuditAction::AUDIT_ACTION_UNSPECIFIED,
    }
}
