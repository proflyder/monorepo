use data_encoding::BASE64URL_NOPAD;
use sha2::{Digest as _, Sha256};

use crate::channel::EnrolmentInvite;
use crate::contract::{
    ATTESTATION_CHALLENGE_LABEL, ENROLMENT_CODE_LABEL, ENROLMENT_NONCE_BYTES,
    ENROLMENT_SECRET_BYTES, INVITE_PREFIX, KEY_COMMITMENT_BYTES, KEY_COMMITMENT_LABEL,
    MAX_RELAY_ADDRESS_CHARS,
};
use crate::frame::decode_canonical;
use crate::key::{KeyDigest, PublicKey};

const CODE_MODULUS: u64 = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a valid enrolment invite")]
pub struct InviteError;

#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub node_key: KeyDigest,
    pub relay_address: String,
    pub secret: [u8; ENROLMENT_SECRET_BYTES],
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Invite")
            .field("node_key", &self.node_key)
            .field("relay_address", &self.relay_address)
            .finish_non_exhaustive()
    }
}

impl Invite {
    #[must_use]
    pub fn to_text(&self) -> String {
        let message = EnrolmentInvite {
            node_key_sha256: self.node_key.as_bytes().to_vec(),
            relay_address: self.relay_address.clone(),
            secret: self.secret.to_vec(),
            ..EnrolmentInvite::default()
        };
        let bytes = buffa::Message::encode_to_vec(&message);
        format!("{INVITE_PREFIX}{}", BASE64URL_NOPAD.encode(&bytes))
    }

    pub fn parse(text: &str) -> Result<Self, InviteError> {
        let encoded = text.strip_prefix(INVITE_PREFIX).ok_or(InviteError)?;
        let bytes = BASE64URL_NOPAD
            .decode(encoded.as_bytes())
            .map_err(|_| InviteError)?;
        let message: EnrolmentInvite = decode_canonical(&bytes).map_err(|_| InviteError)?;
        let address = message.relay_address.as_str();
        let printable = address.bytes().all(|byte| byte.is_ascii_graphic());
        if !printable || !(1..=MAX_RELAY_ADDRESS_CHARS).contains(&address.len()) {
            return Err(InviteError);
        }
        Ok(Self {
            node_key: KeyDigest::try_from(message.node_key_sha256.as_slice())
                .map_err(|_| InviteError)?,
            secret: message
                .secret
                .as_slice()
                .try_into()
                .map_err(|_| InviteError)?,
            relay_address: message.relay_address,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnrolmentKeys<'a> {
    pub node: &'a PublicKey,
    pub channel: &'a PublicKey,
    pub approval: Option<&'a PublicKey>,
}

impl EnrolmentKeys<'_> {
    fn approval_spki(&self) -> &[u8] {
        self.approval.map_or(&[][..], PublicKey::spki)
    }

    #[must_use]
    pub fn commitment(&self) -> [u8; KEY_COMMITMENT_BYTES] {
        let parts = [self.node.spki(), self.channel.spki(), self.approval_spki()];
        labelled_digest(KEY_COMMITMENT_LABEL, &parts)
    }

    #[must_use]
    pub fn confirmation_code(&self, nonce: &[u8; ENROLMENT_NONCE_BYTES]) -> String {
        let commitment = self.commitment();
        let parts = [
            &commitment,
            nonce,
            self.node.spki(),
            self.channel.spki(),
            self.approval_spki(),
        ];
        let digest = labelled_digest(ENROLMENT_CODE_LABEL, &parts);
        let (head, _) = digest.split_first_chunk().expect("a digest has 32 bytes");
        format!("{:08}", u64::from_be_bytes(*head) % CODE_MODULUS)
    }
}

#[must_use]
pub fn attestation_challenge(secret: &[u8; ENROLMENT_SECRET_BYTES]) -> [u8; 32] {
    labelled_digest(ATTESTATION_CHALLENGE_LABEL, &[secret])
}

fn labelled_digest(label: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in std::iter::once(&label.as_bytes()).chain(parts) {
        let length = u32::try_from(part.len()).expect("a part is shorter than 4 GiB");
        hash.update(length.to_be_bytes());
        hash.update(part);
    }
    hash.finalize().into()
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::SigningKey;

    use super::*;

    fn key(seed: u8) -> PublicKey {
        let signing = SigningKey::from_slice(&[seed; 32]).expect("scalar");
        PublicKey::from_verifying(*signing.verifying_key()).expect("key")
    }

    fn invite() -> Invite {
        Invite {
            node_key: key(1).digest(),
            relay_address: "192.0.2.10:7443".to_owned(),
            secret: [9; ENROLMENT_SECRET_BYTES],
        }
    }

    #[test]
    fn an_invite_survives_its_text_form() {
        assert_eq!(Invite::parse(&invite().to_text()), Ok(invite()));
    }

    #[test]
    fn a_damaged_or_foreign_invite_is_refused() {
        let text = invite().to_text();
        for damaged in [
            "",
            INVITE_PREFIX,
            &text[1..],
            &text[..text.len() - 1],
            &format!("{text}AA"),
            &text.replace(INVITE_PREFIX, "agenthub2:"),
        ] {
            assert_eq!(Invite::parse(damaged), Err(InviteError), "{damaged}");
        }
        let spaced = Invite {
            relay_address: "relay example".to_owned(),
            ..invite()
        };
        assert_eq!(Invite::parse(&spaced.to_text()), Err(InviteError));
    }

    #[test]
    fn debug_output_hides_the_secret() {
        assert!(!format!("{:?}", invite()).contains("secret"));
    }

    #[test]
    fn the_code_depends_on_the_nonce_and_on_every_key_and_its_place() {
        let (node, channel, approval, other) = (&key(1), &key(2), &key(3), &key(4));
        let of = |node, channel, approval| EnrolmentKeys {
            node,
            channel,
            approval,
        };
        let nonce = [5; ENROLMENT_NONCE_BYTES];
        let keys = of(node, channel, Some(approval));
        let code = keys.confirmation_code(&nonce);
        assert_eq!(code.len(), 8);
        assert_ne!(code, keys.confirmation_code(&[6; ENROLMENT_NONCE_BYTES]));
        for changed in [
            of(other, channel, Some(approval)),
            of(node, other, Some(approval)),
            of(node, channel, Some(other)),
            of(node, channel, None),
            of(channel, node, Some(approval)),
        ] {
            assert_ne!(code, changed.confirmation_code(&nonce));
            assert_ne!(keys.commitment(), changed.commitment());
        }
    }
}
