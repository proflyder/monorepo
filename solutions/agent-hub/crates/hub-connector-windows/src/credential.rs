use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use data_encoding::BASE64URL_NOPAD;
use hub_protocol::contract::{WEBAUTHN_ORIGIN, WEBAUTHN_RP_ID};
use hub_protocol::key::PublicKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::ecc::from_coordinates;

const FILE: &str = "approval-key.json";
const NEW_FILE: &str = "approval-key.json.new";
const MAX_CREDENTIAL_ID_BYTES: usize = 1023;

const RP_ID_HASH_BYTES: usize = 32;
const COUNTER_BYTES: usize = 4;
const AAGUID_BYTES: usize = 16;
const PRESENT_VERIFIED_ATTESTED: u8 = 0b0100_0101;
const BACKUP_ELIGIBLE: u8 = 0b0000_1000;

const COSE_ES256_HEAD: [u8; 10] = [0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
const COSE_Y_HEAD: [u8; 3] = [0x22, 0x58, 0x20];
const COORDINATE_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum CredentialError {
    #[error("Windows would sync this key to other devices; choose this device")]
    Synced,
    #[error("Windows did not create an ES256 key with user verification")]
    Unsupported,
    #[error("the approval key cannot be read or written: {0}")]
    Io(#[from] io::Error),
    #[error("the file of the approval key is damaged")]
    Format,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub id: Vec<u8>,
    pub key: PublicKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ceremony {
    Create,
    Get,
}

#[must_use]
pub fn client_data(ceremony: Ceremony, challenge: &[u8]) -> Vec<u8> {
    let kind = match ceremony {
        Ceremony::Create => "webauthn.create",
        Ceremony::Get => "webauthn.get",
    };
    let challenge = BASE64URL_NOPAD.encode(challenge);
    format!(
        r#"{{"type":"{kind}","challenge":"{challenge}","origin":"{WEBAUTHN_ORIGIN}","crossOrigin":false}}"#
    )
    .into_bytes()
}

pub fn registered(authenticator_data: &[u8]) -> Result<Credential, CredentialError> {
    let (flags, credential) = split(authenticator_data).ok_or(CredentialError::Unsupported)?;
    if flags & BACKUP_ELIGIBLE != 0 {
        return Err(CredentialError::Synced);
    }
    if flags != PRESENT_VERIFIED_ATTESTED {
        return Err(CredentialError::Unsupported);
    }
    credential.ok_or(CredentialError::Unsupported)
}

fn split(data: &[u8]) -> Option<(u8, Option<Credential>)> {
    let (rp_id_hash, rest) = data.split_first_chunk::<RP_ID_HASH_BYTES>()?;
    if rp_id_hash[..] != Sha256::digest(WEBAUTHN_RP_ID)[..] {
        return None;
    }
    let (flags, rest) = rest.split_first()?;
    let attested = rest.get(COUNTER_BYTES + AAGUID_BYTES..);
    Some((*flags, attested.and_then(credential)))
}

fn credential(data: &[u8]) -> Option<Credential> {
    let (length, rest) = data.split_first_chunk::<2>()?;
    let length = usize::from(u16::from_be_bytes(*length));
    if !(1..=MAX_CREDENTIAL_ID_BYTES).contains(&length) {
        return None;
    }
    let (id, cose) = rest.split_at_checked(length)?;
    Some(Credential {
        id: id.to_vec(),
        key: cose_key(cose)?,
    })
}

fn cose_key(cose: &[u8]) -> Option<PublicKey> {
    let rest = cose.strip_prefix(&COSE_ES256_HEAD)?;
    let (x, rest) = rest.split_at_checked(COORDINATE_BYTES)?;
    from_coordinates(x, rest.strip_prefix(&COSE_Y_HEAD)?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialFile {
    credential_id: String,
    public_key: String,
}

#[derive(Clone, Debug)]
pub struct CredentialStore {
    directory: PathBuf,
}

impl CredentialStore {
    #[must_use]
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
        }
    }

    pub fn load(&self) -> Result<Option<Credential>, CredentialError> {
        let bytes = match fs::read(self.directory.join(FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let file: CredentialFile =
            serde_json::from_slice(&bytes).map_err(|_| CredentialError::Format)?;
        let id = hex::decode(file.credential_id).map_err(|_| CredentialError::Format)?;
        let key = hex::decode(file.public_key).map_err(|_| CredentialError::Format)?;
        let key = PublicKey::from_spki(&key).map_err(|_| CredentialError::Format)?;
        Ok(Some(Credential { id, key }))
    }

    pub fn save(&self, credential: &Credential) -> Result<(), CredentialError> {
        let file = CredentialFile {
            credential_id: hex::encode(&credential.id),
            public_key: hex::encode(credential.key.spki()),
        };
        let new = self.directory.join(NEW_FILE);
        fs::write(&new, serde_json::to_vec_pretty(&file).expect("text"))?;
        Ok(fs::rename(new, self.directory.join(FILE))?)
    }
}

#[cfg(test)]
mod tests {
    use hub_identity::signer::Signer as _;
    use hub_testing::signer;
    use rand::rngs::StdRng;
    use rand::{RngExt as _, SeedableRng as _};

    use super::*;

    fn data(flags: u8) -> Vec<u8> {
        let key = signer(5).public_key().clone();
        let point = &key.spki()[key.spki().len() - 64..];
        [
            &Sha256::digest(WEBAUTHN_RP_ID)[..],
            &[flags],
            &[0; COUNTER_BYTES + AAGUID_BYTES],
            &[0, 3, 9, 9, 9],
            &COSE_ES256_HEAD,
            &point[..32],
            &COSE_Y_HEAD,
            &point[32..],
        ]
        .concat()
    }

    #[test]
    fn a_device_key_with_user_verification_is_accepted() {
        let credential = registered(&data(0x45)).expect("credential");
        assert_eq!(credential.id, [9, 9, 9]);
        assert_eq!(&credential.key, signer(5).public_key());
    }

    #[test]
    fn a_synced_key_is_named_as_such() {
        for flags in [0x4d, 0x5d] {
            assert!(matches!(
                registered(&data(flags)),
                Err(CredentialError::Synced)
            ));
        }
    }

    #[test]
    fn missing_verification_and_other_algorithms_are_refused() {
        let mut rs256 = data(0x45);
        let algorithm = rs256.len() - 77 + 4;
        rs256[algorithm] = 0x39;
        let mut foreign_party = data(0x45);
        foreign_party[0] ^= 1;
        let longer = [&data(0x45)[..], &[0]].concat();
        for wrong in [
            data(0x41),
            data(0x44),
            data(0xc5),
            rs256,
            foreign_party,
            longer,
        ] {
            assert!(matches!(
                registered(&wrong),
                Err(CredentialError::Unsupported)
            ));
        }
        let whole = data(0x45);
        for length in 0..whole.len() {
            assert!(registered(&whole[..length]).is_err(), "{length}");
        }
    }

    #[test]
    fn damaged_data_never_gives_an_oversized_or_unverified_credential() {
        let valid = data(0x45);
        let mut random = StdRng::seed_from_u64(1);
        for _ in 0..20_000 {
            let mut bytes = valid.clone();
            for _ in 0..random.random_range(1..4) {
                let place = random.random_range(0..bytes.len());
                bytes[place] = random.random();
            }
            if let Ok(credential) = registered(&bytes) {
                assert_eq!(bytes[RP_ID_HASH_BYTES], PRESENT_VERIFIED_ATTESTED);
                assert_eq!(credential.id.len(), 3);
            }
        }
    }

    #[test]
    fn the_file_keeps_the_credential_and_reports_damage() {
        let directory = tempfile::tempdir().expect("directory");
        let store = CredentialStore::new(directory.path());
        assert!(store.load().expect("nothing").is_none());
        let credential = registered(&data(0x45)).expect("credential");
        store.save(&credential).expect("save");
        assert_eq!(store.load().expect("load"), Some(credential));
        fs::write(directory.path().join(FILE), "{}").expect("write");
        assert!(matches!(store.load(), Err(CredentialError::Format)));
    }
}
