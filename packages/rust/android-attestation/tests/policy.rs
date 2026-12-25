use android_attestation::{Attestation, Error, Requirement, Roots, UserAuthentication, verify};
use x509_parser::parse_x509_certificate;
use x509_parser::pem::parse_x509_pem;

const ROOT: &str = include_str!("../testdata/root.pem");
const INTERMEDIATE: &str = include_str!("../testdata/inter.pem");
const BIOMETRIC: &str = include_str!("../testdata/leaf-biometric.pem");
const BIOMETRIC_WITH_TIMEOUT: &str = include_str!("../testdata/leaf-biometric-timeout.pem");
const BIOMETRIC_OR_PASSWORD: &str = include_str!("../testdata/leaf1.pem");
const NO_USER_AUTHENTICATION: &str = include_str!("../testdata/leaf-no-user-auth.pem");
const WAIVED_USER_AUTHENTICATION: &str = include_str!("../testdata/leaf-auth-not-required.pem");
const SOFTWARE: &str = include_str!("../testdata/leaf-software.pem");
const IMPORTED: &str = include_str!("../testdata/leaf-imported.pem");
const CHALLENGE: &[u8] = b"test-attestation-nonce";
const NOW: u64 = 1_800_000_000;

fn der(pem: &str) -> Vec<u8> {
    parse_x509_pem(pem.as_bytes()).expect("PEM").1.contents
}

fn public_key(der: &[u8]) -> Vec<u8> {
    let (_, certificate) = parse_x509_certificate(der).expect("certificate");
    certificate.public_key().raw.to_vec()
}

fn check(leaf: &str, policy: UserAuthentication, challenge: &[u8]) -> Result<Attestation, Error> {
    let chain = [der(leaf), der(INTERMEDIATE), der(ROOT)];
    let requirement = Requirement {
        challenge,
        public_key_der: &public_key(&chain[0]),
        user_authentication: policy,
    };
    verify(
        &chain,
        &requirement,
        &Roots::parse_pems(&[ROOT]).expect("roots"),
        NOW,
    )
}

#[test]
fn a_key_without_a_prompt_passes_only_where_no_prompt_is_required() {
    for leaf in [NO_USER_AUTHENTICATION, WAIVED_USER_AUTHENTICATION] {
        assert!(check(leaf, UserAuthentication::NotRequired, CHALLENGE).is_ok());
        for policy in [
            UserAuthentication::Required,
            UserAuthentication::BiometricEachUse,
        ] {
            assert_eq!(
                check(leaf, policy, CHALLENGE),
                Err(Error::UserAuthentication)
            );
        }
    }
}

#[test]
fn a_key_that_takes_a_password_or_stays_open_is_not_biometric_for_each_use() {
    assert!(check(BIOMETRIC, UserAuthentication::BiometricEachUse, CHALLENGE).is_ok());
    for leaf in [BIOMETRIC_OR_PASSWORD, BIOMETRIC_WITH_TIMEOUT] {
        assert!(check(leaf, UserAuthentication::Required, CHALLENGE).is_ok());
        assert_eq!(
            check(leaf, UserAuthentication::BiometricEachUse, CHALLENGE),
            Err(Error::UserAuthentication)
        );
    }
}

#[test]
fn the_other_rules_hold_without_user_authentication() {
    let policy = UserAuthentication::NotRequired;
    assert_eq!(
        check(SOFTWARE, policy, CHALLENGE),
        Err(Error::SecurityLevel)
    );
    assert_eq!(check(IMPORTED, policy, CHALLENGE), Err(Error::Origin));
    assert_eq!(
        check(NO_USER_AUTHENTICATION, policy, b"other"),
        Err(Error::Challenge)
    );
}
