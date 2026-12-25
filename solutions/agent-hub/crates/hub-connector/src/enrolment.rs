use std::time::Duration;

use hub_identity::approval::ApprovalKey;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{Enrol, Enrolled, PrepareEnrolment, ReplaceApprovalKey, Role};
use hub_protocol::contract::{MAX_LIST_ENTRIES, MAX_NAME_BYTES};
use hub_protocol::enrolment::{EnrolmentKeys, Invite};
use hub_protocol::key::{AppId, ClientId};

use crate::channels::{Channels, Endpoint, RelayDialers, StreamOf};
use crate::session::{CallError, Session};

const CONFIRMATION_LIMIT: Duration = Duration::from_secs(6 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnrolledNode {
    pub endpoint: Endpoint,
    pub node_name: String,
    pub client_name: String,
    pub role: Role,
    pub apps: Vec<AppId>,
}

#[must_use]
pub fn endpoint(invite: &Invite) -> Endpoint {
    Endpoint {
        node_key: invite.node_key,
        relay_address: invite.relay_address.clone(),
    }
}

pub struct Enrolment<D: RelayDialers> {
    session: Session<StreamOf<D>>,
    invite: Invite,
    approval: Option<ApprovalKey>,
    client: ClientId,
    code: String,
}

impl<D: RelayDialers> Enrolment<D> {
    pub async fn begin(
        channels: &Channels<D>,
        invite: Invite,
        approval: Option<ApprovalKey>,
    ) -> Result<Self, CallError> {
        let mut session = channels.session(&endpoint(&invite)).await?;
        let node_key = session.node_key().clone();
        let keys = EnrolmentKeys {
            node: &node_key,
            channel: channels.key(),
            approval: approval.as_ref().map(ApprovalKey::public_key),
        };
        let request = PrepareEnrolment {
            key_commitment: keys.commitment().to_vec(),
            ..PrepareEnrolment::default()
        };
        let Response::EnrolmentPrepared(prepared) = session.call(request).await? else {
            return Err(CallError::Protocol);
        };
        let nonce = prepared.nonce.try_into().map_err(|_| CallError::Protocol)?;
        let code = keys.confirmation_code(&nonce);
        Ok(Self {
            session,
            invite,
            approval,
            client: channels.client(),
            code,
        })
    }

    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    pub async fn enrol(mut self) -> Result<EnrolledNode, CallError> {
        let request = Enrol {
            secret: self.invite.secret.to_vec(),
            approval_key: self.approval.as_ref().map(ApprovalKey::to_message).into(),
            ..Enrol::default()
        };
        let answer = self
            .session
            .call_within(request, CONFIRMATION_LIMIT)
            .await?;
        let Response::Enrolled(enrolled) = answer else {
            return Err(CallError::Protocol);
        };
        self.checked(*enrolled)
    }

    pub async fn replace_approval_key(mut self) -> Result<(), CallError> {
        let approval = self.approval.as_ref().ok_or(CallError::NoApprovalKey)?;
        let request = ReplaceApprovalKey {
            secret: self.invite.secret.to_vec(),
            approval_key: Some(approval.to_message()).into(),
            ..ReplaceApprovalKey::default()
        };
        match self
            .session
            .call_within(request, CONFIRMATION_LIMIT)
            .await?
        {
            Response::ApprovalKeyReplaced(_) => Ok(()),
            _ => Err(CallError::Protocol),
        }
    }

    fn checked(&self, enrolled: Enrolled) -> Result<EnrolledNode, CallError> {
        let role = enrolled
            .role
            .as_known()
            .filter(|role| *role != Role::ROLE_UNSPECIFIED)
            .ok_or(CallError::Protocol)?;
        if self.approval.is_none() && role != Role::ROLE_ASSISTANT {
            return Err(CallError::NoApprovalKey);
        }
        let apps = parse_apps(enrolled.app_ids.iter().map(String::as_str))?;
        let named = [&enrolled.node_name, &enrolled.client_name]
            .into_iter()
            .all(|name| is_name(name));
        if !named || enrolled.client_id != self.client.as_str() {
            return Err(CallError::Protocol);
        }
        Ok(EnrolledNode {
            endpoint: endpoint(&self.invite),
            node_name: enrolled.node_name,
            client_name: enrolled.client_name,
            role,
            apps,
        })
    }
}

pub(crate) fn is_name(name: &str) -> bool {
    (1..=MAX_NAME_BYTES).contains(&name.len()) && !name.chars().any(char::is_control)
}

pub(crate) fn parse_apps<'a>(
    apps: impl ExactSizeIterator<Item = &'a str>,
) -> Result<Vec<AppId>, CallError> {
    if apps.len() > MAX_LIST_ENTRIES {
        return Err(CallError::Protocol);
    }
    apps.map(|app| AppId::parse(app).map_err(|_| CallError::Protocol))
        .collect()
}
