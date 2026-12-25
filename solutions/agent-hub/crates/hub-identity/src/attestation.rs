use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use android_attestation::{
    MAX_REVOCATION_LIST_BYTES, Requirement, RevocationList, Roots, UserAuthentication,
};
use hub_protocol::channel::{Attestation, AttestationFormat};
use hub_protocol::key::PublicKey;

use crate::file::{Trusted, read_trusted};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    Channel,
    Approval,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidApp {
    pub package: String,
    pub signing_certificate: [u8; 32],
}

#[derive(Clone, Copy, Debug)]
pub struct KeyClaim<'a> {
    pub key: &'a PublicKey,
    pub key_use: KeyUse,
    pub challenge: &'a [u8; 32],
    pub app: Option<&'a AndroidApp>,
    pub now: SystemTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AttestationError {
    #[error("the attestation format is unknown")]
    Format,
    #[error("the attestation does not prove a suitable hardware key")]
    Refused,
    #[error("no application is configured whose keys may be attested")]
    NoApp,
    #[error("the attestation revocation list is missing or stale")]
    RevocationList,
}

pub trait AttestationVerifier: Send + Sync + 'static {
    fn verify(
        &self,
        attestation: &Attestation,
        claim: &KeyClaim<'_>,
    ) -> Result<(), AttestationError>;
}

pub trait RevocationSource: Send + Sync + 'static {
    fn read(&self) -> Option<RevocationList>;
}

pub struct RevocationFile {
    pub path: PathBuf,
    pub owner: Trusted,
}

impl RevocationSource for RevocationFile {
    fn read(&self) -> Option<RevocationList> {
        let content = read_trusted(&self.path, MAX_REVOCATION_LIST_BYTES, self.owner).ok()?;
        RevocationList::from_stored(&content).ok()
    }
}

pub struct HardwareAttestation {
    android: Roots,
    revocations: Arc<dyn RevocationSource>,
}

impl HardwareAttestation {
    #[must_use]
    pub fn pinned(revocations: Arc<dyn RevocationSource>) -> Self {
        Self::with_android_roots(Roots::pinned(), revocations)
    }

    #[must_use]
    pub const fn with_android_roots(
        android: Roots,
        revocations: Arc<dyn RevocationSource>,
    ) -> Self {
        Self {
            android,
            revocations,
        }
    }
}

impl AttestationVerifier for HardwareAttestation {
    fn verify(
        &self,
        attestation: &Attestation,
        claim: &KeyClaim<'_>,
    ) -> Result<(), AttestationError> {
        if attestation.format.as_known() != Some(AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY)
        {
            return Err(AttestationError::Format);
        }
        let app = claim.app.ok_or(AttestationError::NoApp)?;
        let now_unix = claim
            .now
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AttestationError::Refused)?
            .as_secs();
        let revoked = self
            .revocations
            .read()
            .filter(|list| list.check_age(now_unix).is_ok())
            .ok_or(AttestationError::RevocationList)?;
        let requirement = Requirement {
            challenge: claim.challenge,
            public_key_der: claim.key.spki(),
            user_authentication: match claim.key_use {
                KeyUse::Channel => UserAuthentication::NotRequired,
                KeyUse::Approval => UserAuthentication::BiometricEachUse,
            },
        };
        let proven = android_attestation::verify(
            &attestation.certificates,
            &requirement,
            &self.android,
            now_unix,
        )
        .map_err(|_| AttestationError::Refused)?;
        let own = proven
            .application
            .is_some_and(|found| found.is_exactly(&app.package, &app.signing_certificate));
        if own && !revoked.contains_any(&proven.serials) {
            Ok(())
        } else {
            Err(AttestationError::Refused)
        }
    }
}
