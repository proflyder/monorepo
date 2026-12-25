use std::time::{SystemTime, UNIX_EPOCH};

use android_attestation::{Requirement, Roots, UserAuthentication};

use hub_protocol::channel::{Attestation, AttestationFormat};
use hub_protocol::key::PublicKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    Channel,
    Approval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AttestationError {
    #[error("the attestation format is unknown")]
    Format,
    #[error("the attestation does not prove a suitable hardware key")]
    Refused,
}

pub trait AttestationVerifier: Send + Sync + 'static {
    fn verify(
        &self,
        attestation: &Attestation,
        key: &PublicKey,
        key_use: KeyUse,
        challenge: &[u8; 32],
        now: SystemTime,
    ) -> Result<(), AttestationError>;
}

pub struct HardwareAttestation {
    android: Roots,
}

impl HardwareAttestation {
    #[must_use]
    pub fn pinned() -> Self {
        Self::with_android_roots(Roots::pinned())
    }

    #[must_use]
    pub const fn with_android_roots(android: Roots) -> Self {
        Self { android }
    }
}

impl AttestationVerifier for HardwareAttestation {
    fn verify(
        &self,
        attestation: &Attestation,
        key: &PublicKey,
        key_use: KeyUse,
        challenge: &[u8; 32],
        now: SystemTime,
    ) -> Result<(), AttestationError> {
        if attestation.format.as_known() != Some(AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY)
        {
            return Err(AttestationError::Format);
        }
        let requirement = Requirement {
            challenge,
            public_key_der: key.spki(),
            user_authentication: match key_use {
                KeyUse::Channel => UserAuthentication::NotRequired,
                KeyUse::Approval => UserAuthentication::BiometricEachUse,
            },
        };
        let now_unix = now
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AttestationError::Refused)?
            .as_secs();
        android_attestation::verify(
            &attestation.certificates,
            &requirement,
            &self.android,
            now_unix,
        )
        .map(|_| ())
        .map_err(|_| AttestationError::Refused)
    }
}
