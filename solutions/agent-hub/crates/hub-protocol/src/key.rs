use std::fmt;

use data_encoding::{BASE32_NOPAD, Encoding, Specification};
use p256::ecdsa::VerifyingKey;
use p256::pkcs8::{DecodePublicKey as _, EncodePublicKey as _};
use sha2::{Digest as _, Sha256};

use crate::contract::{MAX_APP_ID_CHARS, SERVER_NAME_SUFFIX};

const ID_BYTES: usize = 20;
const ID_CHARS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("not a P-256 public key in uncompressed SubjectPublicKeyInfo form")]
    PublicKey,
    #[error("a key digest is 32 bytes")]
    Digest,
    #[error("an identifier is 32 lower-case base32 characters")]
    Id,
    #[error("an application identifier is 1 to 32 characters of a-z, 0-9 and inner hyphens")]
    AppId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    verifying: VerifyingKey,
    spki: Vec<u8>,
}

impl PublicKey {
    pub fn from_spki(spki: &[u8]) -> Result<Self, KeyError> {
        let verifying = VerifyingKey::from_public_key_der(spki).map_err(|_| KeyError::PublicKey)?;
        let key = Self::from_verifying(verifying)?;
        if key.spki != spki {
            return Err(KeyError::PublicKey);
        }
        Ok(key)
    }

    pub fn from_verifying(verifying: VerifyingKey) -> Result<Self, KeyError> {
        let spki = verifying
            .to_public_key_der()
            .map_err(|_| KeyError::PublicKey)?
            .into_vec();
        Ok(Self { verifying, spki })
    }

    #[must_use]
    pub fn spki(&self) -> &[u8] {
        &self.spki
    }

    #[must_use]
    pub const fn verifying(&self) -> &VerifyingKey {
        &self.verifying
    }

    #[must_use]
    pub fn digest(&self) -> KeyDigest {
        KeyDigest(Sha256::digest(&self.spki).into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyDigest([u8; 32]);

impl KeyDigest {
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn id(self) -> String {
        lower_base32().encode(&self.0[..ID_BYTES])
    }
}

impl TryFrom<&[u8]> for KeyDigest {
    type Error = KeyError;

    fn try_from(bytes: &[u8]) -> Result<Self, KeyError> {
        bytes.try_into().map(Self).map_err(|_| KeyError::Digest)
    }
}

fn lower_base32() -> Encoding {
    let mut specification: Specification = BASE32_NOPAD.specification();
    specification.symbols.make_ascii_lowercase();
    specification.encoding().expect("lower-case base32")
}

fn checked_id(text: &str) -> Result<String, KeyError> {
    if text.len() != ID_CHARS || lower_base32().decode(text.as_bytes()).is_err() {
        return Err(KeyError::Id);
    }
    Ok(text.to_owned())
}

macro_rules! key_id {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            pub fn parse(text: &str) -> Result<Self, KeyError> {
                checked_id(text).map(Self)
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<KeyDigest> for $name {
            fn from(digest: KeyDigest) -> Self {
                Self(digest.id())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

key_id!(NodeId);
key_id!(ClientId);

impl NodeId {
    #[must_use]
    pub fn server_name(&self) -> String {
        format!("{}{SERVER_NAME_SUFFIX}", self.0)
    }

    pub fn from_server_name(name: &str) -> Result<Self, KeyError> {
        name.strip_suffix(SERVER_NAME_SUFFIX)
            .ok_or(KeyError::Id)
            .and_then(Self::parse)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppId(String);

impl AppId {
    pub fn parse(text: &str) -> Result<Self, KeyError> {
        let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let valid = (1..=MAX_APP_ID_CHARS).contains(&text.len())
            && text.bytes().all(allowed)
            && !text.starts_with('-')
            && !text.ends_with('-');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(KeyError::AppId)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::SigningKey;
    use p256::elliptic_curve::sec1::ToSec1Point as _;

    use super::*;

    fn key() -> PublicKey {
        let signing = SigningKey::from_slice(&[7; 32]).expect("scalar");
        PublicKey::from_verifying(*signing.verifying_key()).expect("key")
    }

    #[test]
    fn an_identifier_is_a_dns_label_and_survives_the_server_name() {
        let id = NodeId::from(key().digest());
        assert_eq!(id.as_str().len(), 32);
        assert_eq!(NodeId::from_server_name(&id.server_name()), Ok(id));
    }

    #[test]
    fn foreign_and_upper_case_names_are_refused() {
        let id = NodeId::from(key().digest());
        for name in [
            String::new(),
            id.to_string(),
            format!("{id}.example.com"),
            format!("a.{id}{SERVER_NAME_SUFFIX}"),
            id.server_name().to_uppercase(),
        ] {
            assert_eq!(NodeId::from_server_name(&name), Err(KeyError::Id), "{name}");
        }
    }

    #[test]
    fn a_key_has_one_accepted_encoding() {
        let key = key();
        assert_eq!(PublicKey::from_spki(key.spki()), Ok(key.clone()));
        let mut trailing = key.spki().to_vec();
        trailing.push(0);
        assert_eq!(PublicKey::from_spki(&trailing), Err(KeyError::PublicKey));
        let point = key.verifying().as_affine().to_sec1_point(true);
        let mut compressed = key.spki()[..26].to_vec();
        compressed[1] = 0x39;
        compressed[24] = 0x22;
        compressed.truncate(26);
        compressed.extend_from_slice(point.as_bytes());
        assert_eq!(PublicKey::from_spki(&compressed), Err(KeyError::PublicKey));
    }

    #[test]
    fn application_identifiers_are_short_labels() {
        assert!(AppId::parse("web-terminal").is_ok());
        for text in ["", "-a", "a-", "A", "a/b", "a.b", &"a".repeat(33)] {
            assert_eq!(AppId::parse(text), Err(KeyError::AppId), "{text}");
        }
    }
}
