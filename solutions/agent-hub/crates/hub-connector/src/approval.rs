use std::fmt;

use hub_identity::signer::{ApprovalSigner, SignerError};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    ApprovalAccepted, ChallengeRequest, Grant, GrantAction, Role, SignedEnvelope,
};
use hub_protocol::contract::GRANT_PAYLOAD_TYPE;
use hub_protocol::key::{AppId, ClientId};
use hub_protocol::statement::{GrantTerms, StatementError};
use hub_transport::ByteStream;
use tokio::time::{Duration, timeout};

use crate::duration::show_seconds;
use crate::registry::Alias;
use crate::session::{CallError, Session};

const MAX_DECISION: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApprovalFailure {
    #[error(transparent)]
    Call(#[from] CallError),
    #[error(transparent)]
    Statement(#[from] StatementError),
    #[error(transparent)]
    Signer(#[from] SignerError),
    #[error("the request expired before it was confirmed")]
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Open { app: AppId, duration_s: u32 },
    Renew { app: AppId, duration_s: u32 },
    Revoke { client: ClientId },
}

impl Ask {
    fn request(&self, own: &ClientId) -> ChallengeRequest {
        let (action, target, app, duration_s) = match self {
            Self::Open { app, duration_s } => {
                (GrantAction::GRANT_ACTION_OPEN, own, Some(app), *duration_s)
            }
            Self::Renew { app, duration_s } => {
                (GrantAction::GRANT_ACTION_RENEW, own, Some(app), *duration_s)
            }
            Self::Revoke { client } => (GrantAction::GRANT_ACTION_REVOKE_CLIENT, client, None, 0),
        };
        ChallengeRequest {
            action: action.into(),
            target_client_id: target.to_string(),
            app_id: app.map_or_else(String::new, AppId::to_string),
            duration_s,
            ..ChallengeRequest::default()
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Prompt<'a> {
    pub node: &'a Alias,
    pub terms: &'a GrantTerms,
}

impl fmt::Display for Prompt<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (node, terms) = (self.node, self.terms);
        let app = terms.app.as_ref().map_or("", AppId::as_str);
        let duration = show_seconds(terms.duration_s);
        let role = role_name(terms.role);
        match terms.action {
            GrantAction::GRANT_ACTION_OPEN => {
                write!(formatter, "Open {app} on {node} for {duration} as {role}?")
            }
            GrantAction::GRANT_ACTION_RENEW => {
                write!(
                    formatter,
                    "Extend {app} on {node}: {duration} from now as {role}?"
                )
            }
            GrantAction::GRANT_ACTION_REVOKE_CLIENT => {
                write!(formatter, "Remove client {} from {node}?", terms.target())
            }
            GrantAction::GRANT_ACTION_CLOSE | GrantAction::GRANT_ACTION_UNSPECIFIED => {
                write!(formatter, "Close {app} of {} on {node}?", terms.target())
            }
        }
    }
}

#[must_use]
pub const fn role_name(role: Role) -> &'static str {
    match role {
        Role::ROLE_OWNER => "owner",
        Role::ROLE_VIEWER => "viewer",
        Role::ROLE_ASSISTANT => "assistant",
        Role::ROLE_UNSPECIFIED => "unknown",
    }
}

pub trait Approver: Send + Sync {
    fn approve(
        &self,
        prompt: Prompt<'_>,
    ) -> impl Future<Output = Result<SignedEnvelope, SignerError>> + Send;
}

pub trait Consent: Send + Sync + 'static {
    fn confirm(&self, prompt: Prompt<'_>) -> impl Future<Output = bool> + Send;
}

pub struct ConsentingApprover<'a, C, S> {
    pub consent: &'a C,
    pub signer: S,
}

impl<C: Consent, S: ApprovalSigner> Approver for ConsentingApprover<'_, C, S> {
    async fn approve(&self, prompt: Prompt<'_>) -> Result<SignedEnvelope, SignerError> {
        if !self.consent.confirm(prompt).await {
            return Err(SignerError::Cancelled);
        }
        self.signer.approve(prompt.terms).await
    }
}

pub async fn approve<S: ByteStream>(
    session: &mut Session<S>,
    own: &ClientId,
    node: &Alias,
    ask: &Ask,
    approver: &impl Approver,
) -> Result<Option<Grant>, ApprovalFailure> {
    let request = ask.request(own);
    let Response::Challenge(challenge) = session.call(request.clone()).await? else {
        return Err(CallError::Protocol.into());
    };
    let terms = GrantTerms::decode(&challenge.statement)?;
    let node_id = session.node_key().digest().into();
    terms.check_answer(&request, &node_id, own, session.exporter())?;
    let limit = Duration::from_secs(challenge.expires_in_s.into()).min(MAX_DECISION);
    let prompt = Prompt {
        node,
        terms: &terms,
    };
    let envelope = timeout(limit, approver.approve(prompt))
        .await
        .map_err(|_| ApprovalFailure::Expired)??;
    if envelope.payload_type != GRANT_PAYLOAD_TYPE || envelope.payload != challenge.statement {
        return Err(SignerError::Unavailable.into());
    }
    let Response::ApprovalAccepted(accepted) = session.call(envelope).await? else {
        return Err(CallError::Protocol.into());
    };
    Ok(checked(*accepted, &request, own)?)
}

fn checked(
    accepted: ApprovalAccepted,
    request: &ChallengeRequest,
    own: &ClientId,
) -> Result<Option<Grant>, CallError> {
    if accepted.action != request.action {
        return Err(CallError::Protocol);
    }
    let grant = accepted.grant.into_option();
    let fits = grant
        .as_ref()
        .is_none_or(|grant| grant.client_id == own.as_str() && grant.app_id == request.app_id);
    if fits && (grant.is_some() || request.app_id.is_empty()) {
        Ok(grant)
    } else {
        Err(CallError::Protocol)
    }
}
