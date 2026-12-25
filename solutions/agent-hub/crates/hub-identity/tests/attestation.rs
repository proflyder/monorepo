use std::time::{Duration, SystemTime};

use hub_identity::attestation::{
    AttestationError, AttestationVerifier as _, HardwareAttestation, KeyUse,
};
use hub_protocol::channel::{Attestation, AttestationFormat};
use hub_protocol::key::PublicKey;
use x509_parser::parse_x509_certificate;
use x509_parser::pem::parse_x509_pem;

const ROOT: &str =
    include_str!("../../../../../packages/rust/android-attestation/testdata/root.pem");
const INTERMEDIATE: &str =
    include_str!("../../../../../packages/rust/android-attestation/testdata/inter.pem");
const CHANNEL: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-channel.pem"
);
const APPROVAL: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-approval.pem"
);
const SOFTWARE: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-software.pem"
);
const CHALLENGE: [u8; 32] = [0x42; 32];

fn der(pem: &str) -> Vec<u8> {
    parse_x509_pem(pem.as_bytes()).expect("PEM").1.contents
}

fn key(pem: &str) -> PublicKey {
    let der = der(pem);
    let (_, certificate) = parse_x509_certificate(&der).expect("certificate");
    PublicKey::from_spki(certificate.public_key().raw).expect("key")
}

fn check(leaf: &str, key_use: KeyUse, challenge: [u8; 32]) -> Result<(), AttestationError> {
    verify(
        &Attestation {
            format: AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY.into(),
            certificates: [leaf, INTERMEDIATE, ROOT].map(der).to_vec(),
            ..Attestation::default()
        },
        &key(leaf),
        key_use,
        challenge,
    )
}

fn verify(
    attestation: &Attestation,
    key: &PublicKey,
    key_use: KeyUse,
    challenge: [u8; 32],
) -> Result<(), AttestationError> {
    let roots = android_attestation::Roots::parse_pems(&[ROOT]).expect("roots");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    HardwareAttestation::with_android_roots(roots).verify(
        attestation,
        key,
        key_use,
        &challenge,
        now,
    )
}

#[test]
fn each_key_has_its_own_user_authentication_rule() {
    assert_eq!(check(CHANNEL, KeyUse::Channel, CHALLENGE), Ok(()));
    assert_eq!(check(APPROVAL, KeyUse::Approval, CHALLENGE), Ok(()));
    assert_eq!(
        check(CHANNEL, KeyUse::Approval, CHALLENGE),
        Err(AttestationError::Refused)
    );
}

#[test]
fn a_software_key_and_a_foreign_challenge_are_refused() {
    assert_eq!(
        check(SOFTWARE, KeyUse::Channel, CHALLENGE),
        Err(AttestationError::Refused)
    );
    assert_eq!(
        check(CHANNEL, KeyUse::Channel, [0; 32]),
        Err(AttestationError::Refused)
    );
}

#[test]
fn an_attestation_of_another_key_or_form_is_refused() {
    let attestation = Attestation {
        format: AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY.into(),
        certificates: [CHANNEL, INTERMEDIATE, ROOT].map(der).to_vec(),
        ..Attestation::default()
    };
    assert_eq!(
        verify(&attestation, &key(APPROVAL), KeyUse::Channel, CHALLENGE),
        Err(AttestationError::Refused)
    );
    let unknown = Attestation {
        format: 9.into(),
        ..attestation
    };
    assert_eq!(
        verify(&unknown, &key(CHANNEL), KeyUse::Channel, CHALLENGE),
        Err(AttestationError::Format)
    );
}
