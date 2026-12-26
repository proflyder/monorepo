mod application;
mod description;
mod revocation;
mod roots;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use thiserror::Error;
use x509_parser::certificate::X509Certificate;
use x509_parser::parse_x509_certificate;
use x509_parser::time::ASN1Time;

pub use crate::application::ApplicationId;
use crate::description::{KeyDescription, UserAuthenticator, attestation_oid, key_description};
pub use crate::revocation::{
    MAX_REVOCATION_LIST_AGE, MAX_REVOCATION_LIST_BYTES, REVOCATION_LIST_URL, RevocationError,
    RevocationList,
};
pub use crate::roots::Roots;

const MIN_CHAIN_CERTIFICATES: usize = 2;
const MAX_CHAIN_CERTIFICATES: usize = 8;
const SECURITY_LEVEL_TEE: u32 = 1;
const SECURITY_LEVEL_STRONGBOX: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    #[error("attestation chain has {0} certificates, outside 2..=8")]
    Length(usize),
    #[error("attestation certificate {0} does not parse")]
    Parse(usize),
    #[error("attestation certificate {index} ({subject}) is not valid now")]
    Expired { index: usize, subject: String },
    #[error("attestation certificate {0} is not signed by certificate {1}")]
    Link(usize, usize),
    #[error("attestation certificate {0} is not a CA")]
    Authority(usize),
    #[error("attestation verification time is out of range")]
    Clock,
    #[error("attestation chain does not reach a pinned root")]
    Anchor,
    #[error("pinned trust anchors are malformed")]
    Roots,
    #[error("attestation extension is malformed")]
    Extension,
    #[error("attestation challenge differs")]
    Challenge,
    #[error("security level is not TEE or StrongBox")]
    SecurityLevel,
    #[error("attested key differs from the enrolled key")]
    PublicKey,
    #[error("attestation certificate encoding is invalid")]
    Encoding,
    #[error("verified boot is not verified and locked")]
    VerifiedBoot,
    #[error("the key does not have the required user authentication")]
    UserAuthentication,
    #[error("the key was not generated in secure hardware")]
    Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAuthentication {
    NotRequired,
    Required,
    BiometricEachUse,
}

impl UserAuthentication {
    fn accepts(self, authenticator: UserAuthenticator) -> bool {
        match self {
            Self::NotRequired => true,
            Self::Required => authenticator != UserAuthenticator::None,
            Self::BiometricEachUse => authenticator == UserAuthenticator::BiometricEachUse,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Requirement<'a> {
    pub challenge: &'a [u8],
    pub public_key_der: &'a [u8],
    pub user_authentication: UserAuthentication,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    pub security_level: u32,
    pub verified_boot: String,
    pub device_locked: bool,
    pub fingerprint: String,
    pub application: Option<ApplicationId>,
    pub serials: Vec<String>,
}

pub fn decode_chain(chain: &[String]) -> Result<Vec<Vec<u8>>, Error> {
    check_length(chain.len())?;
    chain.iter().map(|item| decode_certificate(item)).collect()
}

pub fn verify(
    chain: &[Vec<u8>],
    requirement: &Requirement<'_>,
    roots: &Roots,
    now_unix: u64,
) -> Result<Attestation, Error> {
    let result = verify_chain(chain, requirement, roots, now_unix);
    if let Err(error) = &result {
        log_rejection(chain, error);
    }
    result
}

fn verify_chain(
    chain: &[Vec<u8>],
    requirement: &Requirement<'_>,
    roots: &Roots,
    now_unix: u64,
) -> Result<Attestation, Error> {
    check_length(chain.len())?;
    let certificates = chain
        .iter()
        .enumerate()
        .map(|(index, der)| {
            parse_x509_certificate(der)
                .map(|(_, certificate)| certificate)
                .map_err(|_| Error::Parse(index))
        })
        .collect::<Result<Vec<_>, _>>()?;
    check_path(&certificates, chain, roots, now_unix)?;
    let leaf = &certificates[0];
    if leaf.public_key().raw != requirement.public_key_der {
        return Err(Error::PublicKey);
    }
    let description = leaf_description(leaf)?;
    check_description(&description, requirement)?;
    Ok(Attestation {
        security_level: description.security_level,
        verified_boot: description.enforced.verified_boot.to_owned(),
        device_locked: description.enforced.device_locked,
        fingerprint: fingerprint(chain, &description),
        application: description.application,
        serials: certificates
            .iter()
            .map(|certificate| revocation::serial_text(certificate.raw_serial()))
            .collect(),
    })
}

fn check_length(certificates: usize) -> Result<(), Error> {
    if (MIN_CHAIN_CERTIFICATES..=MAX_CHAIN_CERTIFICATES).contains(&certificates) {
        Ok(())
    } else {
        Err(Error::Length(certificates))
    }
}

fn check_path(
    certificates: &[X509Certificate<'_>],
    ders: &[Vec<u8>],
    roots: &Roots,
    now_unix: u64,
) -> Result<(), Error> {
    let now = ASN1Time::from_timestamp(i64::try_from(now_unix).unwrap_or(i64::MAX))
        .map_err(|_| Error::Clock)?;
    let anchor_index = certificates.len() - 1;
    let anchored = roots.anchor(&certificates[anchor_index], &ders[anchor_index]);
    for (index, certificate) in certificates.iter().enumerate() {
        if anchored && index == anchor_index {
            continue;
        }
        if !certificate.validity().is_valid_at(now) {
            return Err(Error::Expired {
                index,
                subject: certificate.subject().to_string(),
            });
        }
    }
    for (index, pair) in certificates.windows(2).enumerate() {
        pair[0]
            .verify_signature(Some(pair[1].public_key()))
            .map_err(|_| Error::Link(index, index + 1))?;
    }
    for (offset, certificate) in certificates[1..].iter().enumerate() {
        if !certificate
            .basic_constraints()
            .ok()
            .flatten()
            .is_some_and(|constraints| constraints.value.ca)
        {
            return Err(Error::Authority(offset + 1));
        }
    }
    if anchored { Ok(()) } else { Err(Error::Anchor) }
}

fn leaf_description(leaf: &X509Certificate<'_>) -> Result<KeyDescription, Error> {
    let oid = attestation_oid();
    leaf.extensions()
        .iter()
        .find(|extension| extension.oid == oid)
        .ok_or(Error::Extension)
        .and_then(|extension| key_description(extension.value))
}

fn check_description(
    description: &KeyDescription,
    requirement: &Requirement<'_>,
) -> Result<(), Error> {
    if !bool::from(description.challenge.ct_eq(requirement.challenge)) {
        return Err(Error::Challenge);
    }
    if ![
        description.security_level,
        description.keymint_security_level,
    ]
    .iter()
    .all(|level| matches!(*level, SECURITY_LEVEL_TEE | SECURITY_LEVEL_STRONGBOX))
    {
        return Err(Error::SecurityLevel);
    }
    let enforced = &description.enforced;
    if !enforced.device_locked || enforced.verified_boot != "verified" {
        tracing::warn!(
            security_level = description.security_level,
            verified_boot = enforced.verified_boot,
            device_locked = enforced.device_locked,
            "key attestation rejected an unverified boot state"
        );
        return Err(Error::VerifiedBoot);
    }
    if !requirement
        .user_authentication
        .accepts(enforced.authentication.authenticator())
    {
        tracing::warn!(
            required = ?requirement.user_authentication,
            hardware = ?enforced.authentication,
            software = ?description.software_authentication,
            "key attestation rejected the user authentication"
        );
        return Err(Error::UserAuthentication);
    }
    if enforced.generated {
        Ok(())
    } else {
        Err(Error::Origin)
    }
}

fn fingerprint(ders: &[Vec<u8>], description: &KeyDescription) -> String {
    let mut hasher = Sha256::new();
    for der in ders {
        hasher.update(u64::try_from(der.len()).unwrap_or(u64::MAX).to_be_bytes());
        hasher.update(der);
    }
    hasher.update(&description.challenge);
    hasher.update(description.security_level.to_be_bytes());
    hasher.update([u8::from(description.enforced.device_locked)]);
    hex::encode(hasher.finalize())
}

fn decode_certificate(item: &str) -> Result<Vec<u8>, Error> {
    let normalized = item
        .trim()
        .chars()
        .map(|character| match character {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .collect::<String>();
    STANDARD_NO_PAD
        .decode(normalized.trim_end_matches('='))
        .map_err(|_| Error::Encoding)
}

fn log_rejection(chain: &[Vec<u8>], error: &Error) {
    let certificates = chain
        .iter()
        .take(MAX_CHAIN_CERTIFICATES)
        .enumerate()
        .map(|(index, der)| describe_certificate(index, der))
        .collect::<Vec<_>>();
    tracing::warn!(
        chain_length = chain.len(),
        certificates = %certificates.join("; "),
        error = %error,
        "key attestation chain rejected"
    );
}

fn describe_certificate(index: usize, der: &[u8]) -> String {
    let Ok((_, certificate)) = parse_x509_certificate(der) else {
        return format!("{index}: does not parse");
    };
    format!(
        "{index}: subject={} issuer={} not_after={}",
        certificate.subject(),
        certificate.issuer(),
        certificate.validity().not_after
    )
}
