use std::time::Duration;

use hub_identity::approval::ApprovalKey;
use hub_identity::attestation::KeyUse;
use hub_identity::entropy::random;
use hub_policy::{AuditEvent, Policy as _};
use hub_protocol::channel::{
    ApprovalKeyReplaced, Attestation, AuditAction, DenyCode, Enrol, Enrolled, ReplaceApprovalKey,
    Role,
};
use hub_protocol::enrolment::{Invite, attestation_challenge, confirmation_code};
use hub_protocol::key::{AppId, ClientId, PublicKey};
use tokio::sync::oneshot;

use super::desk::{Candidate, Claim, ClaimError, DeskError, Invitation, Outcome, Purpose, Ticket};
use super::{Access, NewClient, Refusal};
use crate::config::is_display_name;
use crate::lock;
use crate::metrics::Refused;
use crate::state::{Client, RegistryError};

const REFUSED: DenyCode = DenyCode::DENY_CODE_ENROLMENT_REFUSED;

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Desk(#[from] DeskError),
    #[error("the node is locked")]
    Locked,
    #[error("the configuration is not usable")]
    Config,
    #[error("the name is not 1 to 64 bytes of printable text")]
    Name,
    #[error("name at least one application")]
    NoApps,
    #[error("the configuration does not give {0} to this role")]
    App(AppId),
    #[error("{0}")]
    Client(#[from] RegistryError),
    #[error("the system gives no random bytes")]
    Entropy,
}

pub struct OpenInvite {
    pub ticket: Ticket,
    pub text: String,
}

pub struct EnrolmentRequest<'a> {
    pub channel: &'a PublicKey,
    pub enrolled: Option<ClientId>,
    pub secret: &'a [u8],
    pub approval: Option<&'a hub_protocol::channel::ApprovalKey>,
    pub channel_attestation: Option<&'a Attestation>,
    pub approval_attestation: Option<&'a Attestation>,
}

impl<'a> EnrolmentRequest<'a> {
    #[must_use]
    pub fn enrol(channel: &'a PublicKey, enrolled: Option<ClientId>, request: &'a Enrol) -> Self {
        Self {
            channel,
            enrolled,
            secret: &request.secret,
            approval: request.approval_key.as_option(),
            channel_attestation: request.channel_attestation.as_option(),
            approval_attestation: request.approval_attestation.as_option(),
        }
    }

    #[must_use]
    pub fn replace(
        channel: &'a PublicKey,
        client: ClientId,
        request: &'a ReplaceApprovalKey,
    ) -> Self {
        Self {
            channel,
            enrolled: Some(client),
            secret: &request.secret,
            approval: request.approval_key.as_option(),
            channel_attestation: None,
            approval_attestation: request.approval_attestation.as_option(),
        }
    }
}

struct Keys {
    channel: PublicKey,
    approval: Option<ApprovalKey>,
    attested: bool,
}

pub struct PendingEnrolment {
    number: u64,
    purpose: Purpose,
    keys: Keys,
    pub time_left: Duration,
    pub confirmed: oneshot::Receiver<oneshot::Sender<Outcome>>,
}

pub enum Finished {
    Enrolled(Enrolled),
    Replaced(ApprovalKeyReplaced),
}

impl Access {
    pub fn open_enrolment(&self, invitation: Invitation) -> Result<OpenInvite, OpenError> {
        let config = self.config.current();
        if !self.config.is_valid() {
            return Err(OpenError::Config);
        }
        if self.node_lock.is_locked() {
            return Err(OpenError::Locked);
        }
        match &invitation.purpose {
            Purpose::Enrol(client) => self.check_invited(client)?,
            Purpose::ReplaceApprovalKey(client) => {
                self.clients.get(client).ok_or(RegistryError::Unknown)?;
            }
        }
        let secret = random(&*self.entropy).map_err(|_| OpenError::Entropy)?;
        let ticket = self.desk.open(invitation, secret, self.clock.boot_time())?;
        let invite = Invite {
            node_key: self.node.digest(),
            relay_address: config.client_relay_address.clone(),
            secret,
        };
        Ok(OpenInvite {
            ticket,
            text: invite.to_text(),
        })
    }

    fn check_invited(&self, client: &NewClient) -> Result<(), OpenError> {
        if !is_display_name(&client.name) {
            return Err(OpenError::Name);
        }
        if client.apps.is_empty() {
            return Err(OpenError::NoApps);
        }
        let missing = client
            .apps
            .iter()
            .find(|app| self.config.max_duration(client.role, app).is_none());
        missing.map_or(Ok(()), |app| Err(OpenError::App(app.clone())))
    }

    pub fn prepare_enrolment(
        &self,
        request: &EnrolmentRequest<'_>,
    ) -> Result<PendingEnrolment, Refusal> {
        let now = self.clock.boot_time();
        let claim = self.desk.claim(request.secret, now).map_err(|error| {
            match error {
                ClaimError::Closed => self.metrics.refused(Refused::NotEnrolled),
                ClaimError::WrongSecret => self.refuse_enrolment(request, None),
            }
            REFUSED
        })?;
        let purpose = claim.invitation.purpose.clone();
        let time_left = claim.expires.saturating_since(now);
        let number = claim.number;
        let keys = match self.check_keys(request, &claim.invitation) {
            Ok(keys) => keys,
            Err(error) => {
                self.refuse_enrolment(request, Some(&purpose));
                claim.present(Err(error));
                return Err(REFUSED.into());
            }
        };
        let confirmed = self.present(claim, &keys);
        Ok(PendingEnrolment {
            number,
            purpose,
            keys,
            time_left,
            confirmed,
        })
    }

    fn present(&self, claim: Claim, keys: &Keys) -> oneshot::Receiver<oneshot::Sender<Outcome>> {
        let (confirm, confirmed) = oneshot::channel();
        let approval = keys.approval.as_ref().map(ApprovalKey::public_key);
        claim.present(Ok(Candidate {
            client: ClientId::from(keys.channel.digest()),
            code: confirmation_code(&self.node, &keys.channel, approval),
            attested: keys.attested,
            confirm,
        }));
        confirmed
    }

    fn check_keys(
        &self,
        request: &EnrolmentRequest<'_>,
        invitation: &Invitation,
    ) -> Result<Keys, DeskError> {
        let approval = request
            .approval
            .map(ApprovalKey::from_message)
            .transpose()
            .map_err(|_| DeskError::Keys)?;
        let approval_key = approval.as_ref().map(ApprovalKey::public_key);
        if approval_key == Some(request.channel) {
            return Err(DeskError::Keys);
        }
        let enrols = match &invitation.purpose {
            Purpose::Enrol(client) => {
                let complete = approval.is_some() || client.role == Role::ROLE_ASSISTANT;
                if request.enrolled.is_some() || !complete {
                    return Err(DeskError::Keys);
                }
                let keys: Vec<&PublicKey> = std::iter::once(request.channel)
                    .chain(approval_key)
                    .collect();
                self.clients.check_new(&keys).map_err(|_| DeskError::Keys)?;
                true
            }
            Purpose::ReplaceApprovalKey(client) => {
                let key = approval_key.ok_or(DeskError::Keys)?;
                if request.enrolled.as_ref() != Some(client) {
                    return Err(DeskError::Keys);
                }
                self.clients
                    .check_unused(&[key])
                    .map_err(|_| DeskError::Keys)?;
                false
            }
        };
        let mut checks = Vec::new();
        if enrols {
            checks.push((
                request.channel_attestation,
                request.channel,
                KeyUse::Channel,
            ));
        }
        if let Some(key) = approval_key {
            checks.push((request.approval_attestation, key, KeyUse::Approval));
        }
        let attested = self.check_attestations(request.secret, &checks)?;
        if invitation.require_attestation && !attested {
            return Err(DeskError::Attestation);
        }
        Ok(Keys {
            channel: request.channel.clone(),
            approval,
            attested,
        })
    }

    fn check_attestations(
        &self,
        secret: &[u8],
        checks: &[(Option<&Attestation>, &PublicKey, KeyUse)],
    ) -> Result<bool, DeskError> {
        let secret = secret.try_into().map_err(|_| DeskError::Keys)?;
        let challenge = attestation_challenge(secret);
        let now = self.clock.wall_time();
        let mut attested = true;
        for (attestation, key, key_use) in checks {
            match attestation {
                Some(attestation) => self
                    .attestation
                    .verify(attestation, key, *key_use, &challenge, now)
                    .map_err(|_| DeskError::Attestation)?,
                None => attested = false,
            }
        }
        Ok(attested)
    }

    pub fn finish_enrolment(
        &self,
        pending: PendingEnrolment,
        report: oneshot::Sender<Outcome>,
    ) -> Result<Finished, Refusal> {
        let transition = lock(&self.transition);
        let client = ClientId::from(pending.keys.channel.digest());
        let result = self.try_finish(pending);
        drop(transition);
        let _ = report.send(result.as_ref().map(|_| client).map_err(|error| *error));
        result.map_err(|_| REFUSED.into())
    }

    fn try_finish(&self, pending: PendingEnrolment) -> Result<Finished, DeskError> {
        let now = self.clock.boot_time();
        if self.node_lock.is_locked() || !self.desk.is_open(pending.number, now) {
            return Err(DeskError::Ended);
        }
        match pending.purpose {
            Purpose::Enrol(new) => self.enrol(new, pending.keys).map(Finished::Enrolled),
            Purpose::ReplaceApprovalKey(client) => self
                .replace_approval_key(&client, pending.keys.approval)
                .map(Finished::Replaced),
        }
    }

    fn enrol(&self, new: NewClient, keys: Keys) -> Result<Enrolled, DeskError> {
        let now = self.clock.wall_time();
        let client = Client {
            name: new.name,
            role: new.role,
            channel: keys.channel,
            approval: keys.approval,
            apps: new.apps,
            enrolled_at: now,
            last_seen: now,
        };
        self.store_enrolment(
            self.event(AuditAction::AUDIT_ACTION_ENROL, Some(&client)),
            || self.clients.add(&client),
        )?;
        Ok(Enrolled {
            client_id: client.id().to_string(),
            client_name: client.name,
            role: client.role.into(),
            node_name: self.config.current().node_name.clone(),
            app_ids: client.apps.iter().map(AppId::to_string).collect(),
            ..Enrolled::default()
        })
    }

    fn replace_approval_key(
        &self,
        id: &ClientId,
        approval: Option<ApprovalKey>,
    ) -> Result<ApprovalKeyReplaced, DeskError> {
        let approval = approval.ok_or(DeskError::Keys)?;
        let client = self.clients.get(id).ok_or(DeskError::Ended)?;
        let event = self.event(
            AuditAction::AUDIT_ACTION_REPLACE_APPROVAL_KEY,
            Some(&client),
        );
        let closed = self.grants.take_where(|grant| grant.key.client == *id);
        self.end_grants(closed, AuditAction::AUDIT_ACTION_CLOSE_GRANT);
        self.challenges.forget_client(id);
        self.store_enrolment(event, || self.clients.replace_approval(id, approval))?;
        self.lockout.forget(id);
        Ok(ApprovalKeyReplaced::default())
    }

    fn store_enrolment(
        &self,
        event: AuditEvent,
        store: impl FnOnce() -> Result<(), RegistryError>,
    ) -> Result<(), DeskError> {
        self.recorder
            .require(event.clone())
            .map_err(|_| DeskError::NotStored)?;
        store().map_err(|error| {
            tracing::error!(%error, "an enrolment could not be stored");
            self.recorder.note(AuditEvent {
                outcome: Err(DenyCode::DENY_CODE_INTERNAL),
                ..event
            });
            DeskError::NotStored
        })
    }

    pub fn decline_enrolment(&self, pending: &PendingEnrolment) -> Refusal {
        self.recorder.refusal(AuditEvent {
            client: Some(ClientId::from(pending.keys.channel.digest())),
            outcome: Err(REFUSED),
            ..self.event(enrolment_action(Some(&pending.purpose)), None)
        });
        REFUSED.into()
    }

    fn refuse_enrolment(&self, request: &EnrolmentRequest<'_>, purpose: Option<&Purpose>) {
        self.recorder.refusal(AuditEvent {
            client: Some(ClientId::from(request.channel.digest())),
            outcome: Err(REFUSED),
            ..self.event(enrolment_action(purpose), None)
        });
    }
}

const fn enrolment_action(purpose: Option<&Purpose>) -> AuditAction {
    match purpose {
        Some(Purpose::ReplaceApprovalKey(_)) => AuditAction::AUDIT_ACTION_REPLACE_APPROVAL_KEY,
        Some(Purpose::Enrol(_)) | None => AuditAction::AUDIT_ACTION_ENROL,
    }
}
