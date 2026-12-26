use std::sync::Arc;
use std::time::{Duration, SystemTime};

use android_attestation::RevocationList;
use hub_identity::account::{Account, own_account};
use hub_identity::attestation::{
    AndroidApp, AttestationError, AttestationVerifier as _, HardwareAttestation, KeyClaim, KeyUse,
    RevocationFile, RevocationSource,
};
use hub_identity::file::{Trusted, create_private};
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
const OTHER_APP: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-other-app.pem"
);
const OTHER_SIGNER: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-other-signer.pem"
);
const NO_APP: &str = include_str!(
    "../../../../../packages/rust/android-attestation/testdata/leaf-binary-no-app.pem"
);
const CHALLENGE: [u8; 32] = [0x42; 32];
const NOW: u64 = 1_800_000_000;
const DAY: u64 = 24 * 3600;

fn der(pem: &str) -> Vec<u8> {
    parse_x509_pem(pem.as_bytes()).expect("PEM").1.contents
}

fn key(pem: &str) -> PublicKey {
    let der = der(pem);
    let (_, certificate) = parse_x509_certificate(&der).expect("certificate");
    PublicKey::from_spki(certificate.public_key().raw).expect("key")
}

struct Listed(Option<RevocationList>);

impl RevocationSource for Listed {
    fn read(&self) -> Option<RevocationList> {
        self.0.clone()
    }
}

fn revoked(serial: &str, fetched_at: u64) -> Listed {
    let published = format!(r#"{{"entries":{{"{serial}":{{"status":"REVOKED"}}}}}}"#);
    Listed(RevocationList::from_published(published.as_bytes(), fetched_at).ok())
}

fn app() -> AndroidApp {
    AndroidApp {
        package: "org.example.app".to_owned(),
        signing_certificate: [7; 32],
    }
}

fn attestation(leaf: &str) -> Attestation {
    Attestation {
        format: AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY.into(),
        certificates: [leaf, INTERMEDIATE, ROOT].map(der).to_vec(),
        ..Attestation::default()
    }
}

fn check(leaf: &str, key_use: KeyUse, challenge: [u8; 32]) -> Result<(), AttestationError> {
    verify(&attestation(leaf), &key(leaf), key_use, challenge)
}

fn verify(
    attestation: &Attestation,
    key: &PublicKey,
    key_use: KeyUse,
    challenge: [u8; 32],
) -> Result<(), AttestationError> {
    let claim = KeyClaim {
        key,
        key_use,
        challenge: &challenge,
        app: Some(&app()),
        now: SystemTime::UNIX_EPOCH + Duration::from_secs(NOW),
    };
    verifier(revoked("1", NOW)).verify(attestation, &claim)
}

fn verifier(revocations: Listed) -> HardwareAttestation {
    let roots = android_attestation::Roots::parse_pems(&[ROOT]).expect("roots");
    HardwareAttestation::with_android_roots(roots, Arc::new(revocations))
}

fn check_channel(
    leaf: &str,
    app: Option<&AndroidApp>,
    revocations: Listed,
) -> Result<(), AttestationError> {
    let claim = KeyClaim {
        key: &key(leaf),
        key_use: KeyUse::Channel,
        challenge: &CHALLENGE,
        app,
        now: SystemTime::UNIX_EPOCH + Duration::from_secs(NOW),
    };
    verifier(revocations).verify(&attestation(leaf), &claim)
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
    let attestation = attestation(CHANNEL);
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

#[test]
fn only_a_key_of_the_configured_application_is_attested() {
    assert_eq!(
        check_channel(CHANNEL, Some(&app()), revoked("1", NOW)),
        Ok(())
    );
    for leaf in [OTHER_APP, OTHER_SIGNER, NO_APP] {
        assert_eq!(
            check_channel(leaf, Some(&app()), revoked("1", NOW)),
            Err(AttestationError::Refused)
        );
    }
    assert_eq!(
        check_channel(CHANNEL, None, revoked("1", NOW)),
        Err(AttestationError::NoApp)
    );
}

#[test]
fn a_listed_certificate_of_the_chain_is_refused() {
    for listed in [CHANNEL, INTERMEDIATE, ROOT] {
        let der = der(listed);
        let (_, certificate) = parse_x509_certificate(&der).expect("certificate");
        let serial = certificate.raw_serial_as_string().replace(':', "");
        assert_eq!(
            check_channel(CHANNEL, Some(&app()), revoked(&serial, NOW)),
            Err(AttestationError::Refused)
        );
    }
}

#[test]
fn without_a_fresh_revocation_list_nothing_is_attested() {
    assert_eq!(
        check_channel(CHANNEL, Some(&app()), revoked("1", NOW - DAY)),
        Ok(())
    );
    for list in [
        Listed(None),
        revoked("1", NOW - DAY - 1),
        revoked("1", NOW + 1),
    ] {
        assert_eq!(
            check_channel(CHANNEL, Some(&app()), list),
            Err(AttestationError::RevocationList)
        );
    }
}

#[cfg(unix)]
const fn another_account(account: Account) -> Account {
    account + 1
}

#[cfg(windows)]
const fn another_account(_account: Account) -> Account {
    hub_identity::account::ADMINISTRATOR
}

#[test]
fn the_revocation_file_is_read_only_from_its_owner() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("revocations.json");
    let list = revoked("1", NOW).0.expect("list");
    create_private(&path, list.to_stored().as_ref()).expect("write");
    let owner = own_account().expect("account");
    let file = |owner| RevocationFile {
        path: path.clone(),
        owner: Trusted::User(owner),
    };
    assert_eq!(file(owner).read(), Some(list));
    assert_eq!(file(another_account(owner)).read(), None);
    std::fs::write(&path, b"{}").expect("write");
    assert_eq!(file(owner).read(), None);
}
