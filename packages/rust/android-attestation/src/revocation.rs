use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const REVOCATION_LIST_URL: &str = "https://android.googleapis.com/attestation/status";
pub const MAX_REVOCATION_LIST_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_REVOCATION_LIST_AGE: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RevocationError {
    #[error("the attestation revocation list has an unknown form")]
    Form,
    #[error("the attestation revocation list is older than a day or from the future")]
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationList {
    fetched_at: u64,
    serials: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Published {
    entries: BTreeMap<String, IgnoredAny>,
}

impl RevocationList {
    pub fn from_published(content: &[u8], fetched_at: u64) -> Result<Self, RevocationError> {
        let published: Published =
            serde_json::from_slice(content).map_err(|_| RevocationError::Form)?;
        let serials = published
            .entries
            .into_keys()
            .map(|serial| normalized(&serial).ok_or(RevocationError::Form))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if serials.is_empty() {
            return Err(RevocationError::Form);
        }
        Ok(Self {
            fetched_at,
            serials,
        })
    }

    pub fn from_stored(content: &[u8]) -> Result<Self, RevocationError> {
        serde_json::from_slice(content).map_err(|_| RevocationError::Form)
    }

    pub fn to_stored(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a list of text serializes")
    }

    pub fn check_age(&self, now_unix: u64) -> Result<(), RevocationError> {
        now_unix
            .checked_sub(self.fetched_at)
            .filter(|age| *age <= MAX_REVOCATION_LIST_AGE.as_secs())
            .map(|_| ())
            .ok_or(RevocationError::Stale)
    }

    #[must_use]
    pub fn contains_any(&self, serials: &[String]) -> bool {
        serials.iter().any(|serial| self.serials.contains(serial))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.serials.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.serials.is_empty()
    }
}

pub fn serial_text(serial: &[u8]) -> String {
    let text = hex::encode(serial);
    text.trim_start_matches('0').to_owned()
}

fn normalized(serial: &str) -> Option<String> {
    let valid = !serial.is_empty() && serial.bytes().all(|byte| byte.is_ascii_hexdigit());
    valid.then(|| serial.trim_start_matches('0').to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLISHED: &[u8] = br#"{"entries":{
        "2C8cdddfd5e03bfc":{"status":"REVOKED","reason":"KEY_COMPROMISE"},
        "0ab1":{"status":"SUSPENDED","expires":"2030-01-01"}
    }}"#;

    fn list() -> RevocationList {
        RevocationList::from_published(PUBLISHED, 1_000_000).expect("list")
    }

    #[test]
    fn every_listed_serial_is_found_in_any_spelling() {
        let serials = [
            serial_text(&[0x2c, 0x8c, 0xdd, 0xdf, 0xd5, 0xe0, 0x3b, 0xfc]),
            serial_text(&[0, 0x0a, 0xb1]),
        ];
        for serial in serials {
            assert!(list().contains_any(&["1".to_owned(), serial]));
        }
        assert!(!list().contains_any(&["2c8cdddfd5e03bfd".to_owned()]));
        assert_eq!(list().len(), 2);
    }

    #[test]
    fn the_stored_form_keeps_the_list() {
        let stored = list().to_stored();
        assert_eq!(RevocationList::from_stored(&stored), Ok(list()));
        for length in 0..stored.len() {
            assert_eq!(
                RevocationList::from_stored(&stored[..length]),
                Err(RevocationError::Form)
            );
        }
    }

    #[test]
    fn a_list_of_another_form_is_refused() {
        for content in [
            &b""[..],
            b"{}",
            b"[]",
            b"<html>",
            br#"{"entries":{}}"#,
            br#"{"entries":[]}"#,
            br#"{"entries":{"":{}}}"#,
            br#"{"entries":{"-1":{}}}"#,
            br#"{"entries":{"xyz":{}}}"#,
        ] {
            assert_eq!(
                RevocationList::from_published(content, 0),
                Err(RevocationError::Form)
            );
        }
    }

    #[test]
    fn a_list_serves_for_a_day() {
        let day = MAX_REVOCATION_LIST_AGE.as_secs();
        assert_eq!(list().check_age(1_000_000), Ok(()));
        assert_eq!(list().check_age(1_000_000 + day), Ok(()));
        for now in [999_999, 1_000_001 + day, 0, u64::MAX] {
            assert_eq!(list().check_age(now), Err(RevocationError::Stale));
        }
    }
}
