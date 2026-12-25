use data_encoding::BASE64URL_NOPAD;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use hub_protocol::channel::signed_envelope::Signature;
use hub_protocol::channel::{
    ApprovalKey as ApprovalKeyMessage, ApprovalKeyKind, SignedEnvelope, WebAuthnAssertion,
};
use hub_protocol::contract::{GRANT_PAYLOAD_TYPE, WEBAUTHN_ORIGIN, WEBAUTHN_RP_ID};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::key::PublicKey;
use hub_protocol::statement::GrantTerms;

use crate::verifies;

const RP_ID_HASH_BYTES: usize = 32;
const AUTHENTICATOR_DATA_BYTES: usize = 37;
const USER_PRESENT_AND_VERIFIED: u8 = 0b0000_0101;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApprovalError {
    #[error("the envelope carries another payload type")]
    PayloadType,
    #[error("the payload is not the issued statement")]
    Payload,
    #[error("the signature form does not match the enrolled key")]
    Form,
    #[error("the approval key is not usable")]
    Key,
    #[error("the authenticator did not verify the user for this statement")]
    Assertion,
    #[error("the signature is wrong")]
    Signature,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalKey {
    Ecdsa(PublicKey),
    WebAuthn(PublicKey),
}

impl ApprovalKey {
    #[must_use]
    pub const fn public_key(&self) -> &PublicKey {
        match self {
            Self::Ecdsa(key) | Self::WebAuthn(key) => key,
        }
    }

    pub fn from_message(message: &ApprovalKeyMessage) -> Result<Self, ApprovalError> {
        let key = PublicKey::from_spki(&message.public_key).map_err(|_| ApprovalError::Key)?;
        match message.kind.as_known() {
            Some(ApprovalKeyKind::APPROVAL_KEY_KIND_ECDSA_P256) => Ok(Self::Ecdsa(key)),
            Some(ApprovalKeyKind::APPROVAL_KEY_KIND_WEBAUTHN_ES256) => Ok(Self::WebAuthn(key)),
            Some(ApprovalKeyKind::APPROVAL_KEY_KIND_UNSPECIFIED) | None => Err(ApprovalError::Key),
        }
    }

    #[must_use]
    pub fn to_message(&self) -> ApprovalKeyMessage {
        let kind = match self {
            Self::Ecdsa(_) => ApprovalKeyKind::APPROVAL_KEY_KIND_ECDSA_P256,
            Self::WebAuthn(_) => ApprovalKeyKind::APPROVAL_KEY_KIND_WEBAUTHN_ES256,
        };
        ApprovalKeyMessage {
            kind: kind.into(),
            public_key: self.public_key().spki().to_vec(),
            ..ApprovalKeyMessage::default()
        }
    }
}

pub fn verify(
    envelope: &SignedEnvelope,
    issued: &[u8],
    key: &ApprovalKey,
) -> Result<GrantTerms, ApprovalError> {
    if envelope.payload_type != GRANT_PAYLOAD_TYPE {
        return Err(ApprovalError::PayloadType);
    }
    if envelope.payload != issued {
        return Err(ApprovalError::Payload);
    }
    let signed = pre_authentication_encoding(GRANT_PAYLOAD_TYPE, issued);
    match (key, &envelope.signature) {
        (ApprovalKey::Ecdsa(key), Some(Signature::EcdsaP256Der(signature))) => {
            if !verifies(key, &signed, signature) {
                return Err(ApprovalError::Signature);
            }
        }
        (ApprovalKey::WebAuthn(key), Some(Signature::Webauthn(assertion))) => {
            verify_assertion(key, &signed, assertion)?;
        }
        _ => return Err(ApprovalError::Form),
    }
    GrantTerms::decode(issued).map_err(|_| ApprovalError::Payload)
}

#[must_use]
pub fn webauthn_challenge(signed: &[u8]) -> [u8; 32] {
    Sha256::digest(signed).into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
}

fn verify_assertion(
    key: &PublicKey,
    signed: &[u8],
    assertion: &WebAuthnAssertion,
) -> Result<(), ApprovalError> {
    let data = assertion.authenticator_data.as_slice();
    let client: ClientData = serde_json::from_slice(&assertion.client_data_json)
        .map_err(|_| ApprovalError::Assertion)?;
    let bound = data.len() == AUTHENTICATOR_DATA_BYTES
        && data[..RP_ID_HASH_BYTES] == Sha256::digest(WEBAUTHN_RP_ID)[..]
        && data[RP_ID_HASH_BYTES] == USER_PRESENT_AND_VERIFIED
        && client.kind == "webauthn.get"
        && client.challenge == BASE64URL_NOPAD.encode(&webauthn_challenge(signed))
        && client.origin == WEBAUTHN_ORIGIN
        && !client.cross_origin;
    if !bound {
        return Err(ApprovalError::Assertion);
    }
    let message = [data, &Sha256::digest(&assertion.client_data_json)[..]].concat();
    if verifies(key, &message, &assertion.signature_der) {
        Ok(())
    } else {
        Err(ApprovalError::Signature)
    }
}
