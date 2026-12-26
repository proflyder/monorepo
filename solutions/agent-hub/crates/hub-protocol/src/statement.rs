use buffa::Message as _;

use crate::channel::{ChallengeRequest, GrantAction, GrantStatement, Role};
use crate::contract::{EXPORTER_BYTES, MAX_GRANT_SECONDS, NONCE_BYTES};
use crate::frame::decode_canonical;
use crate::key::{AppId, ClientId, KeyDigest, NodeId};
use crate::tunnel::JoinStatement;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StatementError {
    #[error("the statement is not a canonical encoding of the fields this version knows")]
    Encoding,
    #[error("a field of the statement is missing or out of range")]
    Field,
    #[error("the statement does not fit its action")]
    Action,
    #[error("the statement says something else than the client asked for")]
    NotRequested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantTerms {
    pub node: NodeId,
    pub client: ClientId,
    pub target_key: KeyDigest,
    pub app: Option<AppId>,
    pub role: Role,
    pub action: GrantAction,
    pub duration_s: u32,
    pub until_revoked: bool,
    pub nonce: [u8; NONCE_BYTES],
    pub tls_exporter: [u8; EXPORTER_BYTES],
    pub policy_revision: u64,
}

impl GrantTerms {
    #[must_use]
    pub fn target(&self) -> ClientId {
        ClientId::from(self.target_key)
    }

    pub fn encode(&self) -> Result<Vec<u8>, StatementError> {
        self.check_action()?;
        Ok(GrantStatement {
            node_id: self.node.to_string(),
            client_id: self.client.to_string(),
            target_client_id: self.target().to_string(),
            channel_key_sha256: self.target_key.as_bytes().to_vec(),
            app_id: self.app.as_ref().map_or_else(String::new, AppId::to_string),
            role: self.role.into(),
            action: self.action.into(),
            duration_s: self.duration_s,
            until_revoked: self.until_revoked,
            nonce: self.nonce.to_vec(),
            tls_exporter: self.tls_exporter.to_vec(),
            policy_revision: self.policy_revision,
            ..GrantStatement::default()
        }
        .encode_to_vec())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StatementError> {
        let statement: GrantStatement =
            decode_canonical(bytes).map_err(|_| StatementError::Encoding)?;
        let terms = Self {
            node: NodeId::parse(&statement.node_id).map_err(|_| StatementError::Field)?,
            client: ClientId::parse(&statement.client_id).map_err(|_| StatementError::Field)?,
            target_key: KeyDigest::try_from(statement.channel_key_sha256.as_slice())
                .map_err(|_| StatementError::Field)?,
            app: optional_app(&statement.app_id)?,
            role: statement.role.as_known().ok_or(StatementError::Field)?,
            action: statement.action.as_known().ok_or(StatementError::Field)?,
            duration_s: statement.duration_s,
            until_revoked: statement.until_revoked,
            nonce: exact(&statement.nonce)?,
            tls_exporter: exact(&statement.tls_exporter)?,
            policy_revision: statement.policy_revision,
        };
        if statement.target_client_id != terms.target().as_str() {
            return Err(StatementError::Field);
        }
        terms.check_action()?;
        Ok(terms)
    }

    pub fn check_answer(
        &self,
        request: &ChallengeRequest,
        node: &NodeId,
        client: &ClientId,
        tls_exporter: &[u8; EXPORTER_BYTES],
    ) -> Result<(), StatementError> {
        let same = self.node == *node
            && self.client == *client
            && self.tls_exporter == *tls_exporter
            && request.action == self.action
            && request.target_client_id == self.target().as_str()
            && request.app_id == self.app.as_ref().map_or("", AppId::as_str)
            && request.duration_s == self.duration_s
            && request.until_revoked == self.until_revoked;
        if same {
            Ok(())
        } else {
            Err(StatementError::NotRequested)
        }
    }

    fn check_action(&self) -> Result<(), StatementError> {
        let timed = !self.until_revoked && (1..=MAX_GRANT_SECONDS).contains(&self.duration_s);
        let lasting =
            self.until_revoked && self.duration_s == 0 && self.role == Role::ROLE_ASSISTANT;
        let without_term = !self.until_revoked && self.duration_s == 0;
        let fits = match self.action {
            GrantAction::GRANT_ACTION_OPEN => self.app.is_some() && (timed || lasting),
            GrantAction::GRANT_ACTION_RENEW => self.app.is_some() && timed,
            GrantAction::GRANT_ACTION_CLOSE => self.app.is_some() && without_term,
            GrantAction::GRANT_ACTION_REVOKE_CLIENT => self.app.is_none() && without_term,
            GrantAction::GRANT_ACTION_UNSPECIFIED => false,
        };
        if fits && self.role != Role::ROLE_UNSPECIFIED {
            Ok(())
        } else {
            Err(StatementError::Action)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinTerms {
    pub node: NodeId,
    pub tunnel_key: KeyDigest,
    pub token_sha256: [u8; 32],
    pub tls_exporter: [u8; EXPORTER_BYTES],
}

impl JoinTerms {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        JoinStatement {
            node_id: self.node.to_string(),
            tunnel_key_sha256: self.tunnel_key.as_bytes().to_vec(),
            token_sha256: self.token_sha256.to_vec(),
            tls_exporter: self.tls_exporter.to_vec(),
            ..JoinStatement::default()
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StatementError> {
        let statement: JoinStatement =
            decode_canonical(bytes).map_err(|_| StatementError::Encoding)?;
        Ok(Self {
            node: NodeId::parse(&statement.node_id).map_err(|_| StatementError::Field)?,
            tunnel_key: KeyDigest::try_from(statement.tunnel_key_sha256.as_slice())
                .map_err(|_| StatementError::Field)?,
            token_sha256: exact(&statement.token_sha256)?,
            tls_exporter: exact(&statement.tls_exporter)?,
        })
    }
}

fn optional_app(text: &str) -> Result<Option<AppId>, StatementError> {
    if text.is_empty() {
        return Ok(None);
    }
    AppId::parse(text)
        .map(Some)
        .map_err(|_| StatementError::Field)
}

fn exact<const N: usize>(bytes: &[u8]) -> Result<[u8; N], StatementError> {
    bytes.try_into().map_err(|_| StatementError::Field)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: u8) -> KeyDigest {
        KeyDigest::try_from(&[byte; 32][..]).expect("digest")
    }

    fn terms() -> GrantTerms {
        GrantTerms {
            node: NodeId::from(digest(1)),
            client: ClientId::from(digest(2)),
            target_key: digest(2),
            app: Some(AppId::parse("terminal").expect("app")),
            role: Role::ROLE_OWNER,
            action: GrantAction::GRANT_ACTION_OPEN,
            duration_s: 3600,
            until_revoked: false,
            nonce: [3; NONCE_BYTES],
            tls_exporter: [4; EXPORTER_BYTES],
            policy_revision: 5,
        }
    }

    fn request() -> ChallengeRequest {
        ChallengeRequest {
            action: GrantAction::GRANT_ACTION_OPEN.into(),
            target_client_id: ClientId::from(digest(2)).to_string(),
            app_id: "terminal".to_owned(),
            duration_s: 3600,
            ..ChallengeRequest::default()
        }
    }

    #[test]
    fn statements_round_trip() {
        let bytes = terms().encode().expect("statement");
        assert_eq!(GrantTerms::decode(&bytes), Ok(terms()));
        let join = JoinTerms {
            node: NodeId::from(digest(1)),
            tunnel_key: digest(6),
            token_sha256: [7; 32],
            tls_exporter: [8; EXPORTER_BYTES],
        };
        assert_eq!(JoinTerms::decode(&join.encode()), Ok(join));
    }

    #[test]
    fn a_field_this_version_cannot_show_is_refused() {
        let mut bytes = terms().encode().expect("statement");
        bytes.extend_from_slice(&[0x78, 1]);
        assert_eq!(GrantTerms::decode(&bytes), Err(StatementError::Encoding));
    }

    #[test]
    fn a_repeated_field_is_refused() {
        let mut bytes = terms().encode().expect("statement");
        bytes.extend_from_slice(&[0x40, 1]);
        assert_eq!(GrantTerms::decode(&bytes), Err(StatementError::Encoding));
    }

    #[test]
    fn the_fields_must_fit_the_action() {
        let close = GrantTerms {
            action: GrantAction::GRANT_ACTION_CLOSE,
            duration_s: 0,
            ..terms()
        };
        let revoke = GrantTerms {
            action: GrantAction::GRANT_ACTION_REVOKE_CLIENT,
            app: None,
            ..close.clone()
        };
        let lasting = GrantTerms {
            role: Role::ROLE_ASSISTANT,
            duration_s: 0,
            until_revoked: true,
            ..terms()
        };
        let bytes = lasting.encode().expect("statement");
        assert_eq!(GrantTerms::decode(&bytes), Ok(lasting.clone()));
        assert!(close.encode().is_ok());
        assert!(revoke.encode().is_ok());
        for wrong in [
            GrantTerms {
                role: Role::ROLE_OWNER,
                ..lasting.clone()
            },
            GrantTerms {
                duration_s: 60,
                ..lasting.clone()
            },
            GrantTerms {
                action: GrantAction::GRANT_ACTION_RENEW,
                ..lasting
            },
            GrantTerms {
                until_revoked: true,
                ..close.clone()
            },
            GrantTerms {
                duration_s: 0,
                ..terms()
            },
            GrantTerms {
                duration_s: MAX_GRANT_SECONDS + 1,
                ..terms()
            },
            GrantTerms {
                app: None,
                ..terms()
            },
            GrantTerms {
                role: Role::ROLE_UNSPECIFIED,
                ..terms()
            },
            GrantTerms {
                duration_s: 1,
                ..close
            },
            GrantTerms {
                app: terms().app,
                ..revoke
            },
            GrantTerms {
                action: GrantAction::GRANT_ACTION_UNSPECIFIED,
                ..terms()
            },
        ] {
            assert_eq!(wrong.encode(), Err(StatementError::Action));
        }
    }

    #[test]
    fn the_client_signs_only_what_it_asked_for() {
        let terms = terms();
        let check = |request: &ChallengeRequest, node: u8, client: u8, exporter: u8| {
            terms.check_answer(
                request,
                &NodeId::from(digest(node)),
                &ClientId::from(digest(client)),
                &[exporter; EXPORTER_BYTES],
            )
        };
        assert_eq!(check(&request(), 1, 2, 4), Ok(()));
        let longer = ChallengeRequest {
            duration_s: 7200,
            ..request()
        };
        let other_app = ChallengeRequest {
            app_id: "other".to_owned(),
            ..request()
        };
        let other_target = ChallengeRequest {
            target_client_id: ClientId::from(digest(9)).to_string(),
            ..request()
        };
        let lasting = ChallengeRequest {
            until_revoked: true,
            ..request()
        };
        let renew = ChallengeRequest {
            action: GrantAction::GRANT_ACTION_RENEW.into(),
            ..request()
        };
        for result in [
            check(&longer, 1, 2, 4),
            check(&other_app, 1, 2, 4),
            check(&other_target, 1, 2, 4),
            check(&renew, 1, 2, 4),
            check(&lasting, 1, 2, 4),
            check(&request(), 9, 2, 4),
            check(&request(), 1, 9, 4),
            check(&request(), 1, 2, 9),
        ] {
            assert_eq!(result, Err(StatementError::NotRequested));
        }
    }
}
