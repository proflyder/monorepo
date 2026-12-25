use anyhow::{Context, bail};
use ring::signature::{self, UnparsedPublicKey, VerificationAlgorithm};
use sigstore_verify::crypto::{
    CryptoProvider, Error as CryptoError, FulcioCiClaims, HashContext, SigningScheme,
    install_default_provider,
};
use sigstore_verify::trust_root::{SigstoreInstance, TrustedRoot};
use sigstore_verify::types::{Bundle, HashAlgorithm, Sha256Hash, SignatureContent};
use sigstore_verify::{IdentityMatcher, VerificationPolicy, Verifier};
use std::sync::OnceLock;

pub const PROVENANCE_PREDICATE: &str = "https://slsa.dev/provenance/v1";
pub const IN_TOTO_PAYLOAD: &str = "application/vnd.in-toto+json";
pub const OIDC_ISSUER: &str = "https://token.actions.githubusercontent.com";

#[derive(Debug)]
struct RingProvider;

static RING_PROVIDER: RingProvider = RingProvider;

struct RingHash(ring::digest::Context);

impl HashContext for RingHash {
    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    fn finalize(self: Box<Self>) -> Vec<u8> {
        self.0.finish().as_ref().to_vec()
    }
}

fn ring_algorithm(scheme: SigningScheme) -> Option<&'static dyn VerificationAlgorithm> {
    Some(match scheme {
        SigningScheme::EcdsaP256Sha256 => &signature::ECDSA_P256_SHA256_ASN1,
        SigningScheme::EcdsaP256Sha384 => &signature::ECDSA_P256_SHA384_ASN1,
        SigningScheme::EcdsaP384Sha256 => &signature::ECDSA_P384_SHA256_ASN1,
        SigningScheme::EcdsaP384Sha384 => &signature::ECDSA_P384_SHA384_ASN1,
        SigningScheme::Ed25519 => &signature::ED25519,
        SigningScheme::RsaPkcs1Sha256 => &signature::RSA_PKCS1_2048_8192_SHA256,
        SigningScheme::RsaPkcs1Sha384 => &signature::RSA_PKCS1_2048_8192_SHA384,
        SigningScheme::RsaPkcs1Sha512 => &signature::RSA_PKCS1_2048_8192_SHA512,
        SigningScheme::RsaPssSha256 => &signature::RSA_PSS_2048_8192_SHA256,
        SigningScheme::RsaPssSha384 => &signature::RSA_PSS_2048_8192_SHA384,
        SigningScheme::RsaPssSha512 => &signature::RSA_PSS_2048_8192_SHA512,
        _ => return None,
    })
}

impl CryptoProvider for RingProvider {
    fn hash(
        &self,
        algorithm: HashAlgorithm,
    ) -> sigstore_verify::crypto::Result<Box<dyn HashContext>> {
        let algorithm = match algorithm {
            HashAlgorithm::Sha2256 => &ring::digest::SHA256,
            HashAlgorithm::Sha2384 => &ring::digest::SHA384,
            HashAlgorithm::Sha2512 => &ring::digest::SHA512,
            other => {
                return Err(CryptoError::UnsupportedAlgorithm(format!(
                    "{other:?} is not supported"
                )));
            }
        };
        Ok(Box::new(RingHash(ring::digest::Context::new(algorithm))))
    }

    fn verify_raw(
        &self,
        scheme: SigningScheme,
        spki_pubkey_bytes: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> sigstore_verify::crypto::Result<()> {
        let algorithm = ring_algorithm(scheme).ok_or_else(|| {
            CryptoError::UnsupportedAlgorithm(format!("{} is not supported", scheme.name()))
        })?;
        UnparsedPublicKey::new(algorithm, spki_pubkey_bytes)
            .verify(data, signature)
            .map_err(|_| CryptoError::SignatureInvalid { scheme })
    }

    fn verify_prehashed(
        &self,
        scheme: SigningScheme,
        _spki_pubkey_bytes: &[u8],
        _digest: &[u8],
        _signature: &[u8],
    ) -> sigstore_verify::crypto::Result<()> {
        Err(CryptoError::UnsupportedAlgorithm(format!(
            "prehashed {} is not supported",
            scheme.name()
        )))
    }
}

fn verifier() -> anyhow::Result<&'static Verifier> {
    static VERIFIER: OnceLock<Verifier> = OnceLock::new();
    if let Some(verifier) = VERIFIER.get() {
        return Ok(verifier);
    }
    install_default_provider(&RING_PROVIDER).ok();
    let root = TrustedRoot::from_embedded(SigstoreInstance::PublicGood)
        .context("embedded Sigstore trusted root")?;
    let verifier = Verifier::new(&root).context("Sigstore verifier")?;
    Ok(VERIFIER.get_or_init(|| verifier))
}

#[derive(Clone, Copy, Debug)]
pub struct ReleaseIdentity<'a> {
    pub repository: &'a str,
    pub reference: &'a str,
    pub signer_workflows: &'a [&'a str],
    pub release_workflows: &'a [&'a str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IdentityError {
    #[error("the repository must be an https URL without a trailing slash")]
    Repository,
    #[error("the reference must start with refs/heads/ or refs/tags/")]
    Reference,
    #[error("the signer workflows must be a list of workflow files")]
    SignerWorkflows,
    #[error("the release workflows must be a list of workflow files")]
    ReleaseWorkflows,
}

#[derive(Clone, Debug)]
pub struct Trust {
    repository: String,
    reference: String,
    release_workflows: Vec<String>,
    signers: Vec<String>,
    build_configs: Vec<String>,
}

fn is_repository(value: &str) -> bool {
    value.strip_prefix("https://").is_some_and(|rest| {
        rest.split('/').count() == 3
            && rest.split('/').all(|part| !part.is_empty())
            && !rest.contains(char::is_whitespace)
    })
}

fn is_reference(value: &str) -> bool {
    ["refs/heads/", "refs/tags/"].iter().any(|prefix| {
        value
            .strip_prefix(prefix)
            .is_some_and(|name| !name.is_empty() && !name.contains(char::is_whitespace))
    })
}

fn are_workflows(values: &[&str]) -> bool {
    !values.is_empty()
        && values.iter().all(|value| {
            value
                .strip_prefix(".github/workflows/")
                .is_some_and(|name| {
                    !name.contains('/')
                        && !name.contains('@')
                        && name.len() > ".yml".len()
                        && name.ends_with(".yml")
                })
        })
}

impl Trust {
    pub fn new(identity: &ReleaseIdentity<'_>) -> Result<Self, IdentityError> {
        if !is_repository(identity.repository) {
            return Err(IdentityError::Repository);
        }
        if !is_reference(identity.reference) {
            return Err(IdentityError::Reference);
        }
        if !are_workflows(identity.signer_workflows) {
            return Err(IdentityError::SignerWorkflows);
        }
        if !are_workflows(identity.release_workflows) {
            return Err(IdentityError::ReleaseWorkflows);
        }
        let at_reference = |workflows: &[&str]| {
            workflows
                .iter()
                .map(|workflow| {
                    format!("{}/{workflow}@{}", identity.repository, identity.reference)
                })
                .collect()
        };
        Ok(Self {
            repository: identity.repository.to_owned(),
            reference: identity.reference.to_owned(),
            release_workflows: identity
                .release_workflows
                .iter()
                .map(|&workflow| workflow.to_owned())
                .collect(),
            signers: at_reference(identity.signer_workflows),
            build_configs: at_reference(identity.release_workflows),
        })
    }
}

fn claims_match(claims: &FulcioCiClaims, trust: &Trust) -> bool {
    claims.source_repository_uri.as_deref() == Some(trust.repository.as_str())
        && claims.source_repository_ref.as_deref() == Some(trust.reference.as_str())
        && claims
            .build_config_uri
            .as_ref()
            .is_some_and(|uri| trust.build_configs.contains(uri))
}

fn statement_matches(
    statement: &serde_json::Value,
    name: &str,
    sha256: &str,
    trust: &Trust,
) -> bool {
    if statement["predicateType"] != PROVENANCE_PREDICATE {
        return false;
    }
    let subject = statement["subject"].as_array().is_some_and(|subjects| {
        subjects
            .iter()
            .any(|s| s["name"] == name && s["digest"]["sha256"] == sha256)
    });
    let workflow = &statement["predicate"]["buildDefinition"]["externalParameters"]["workflow"];
    subject
        && workflow["repository"] == trust.repository.as_str()
        && workflow["ref"] == trust.reference.as_str()
        && workflow["path"]
            .as_str()
            .is_some_and(|path| trust.release_workflows.iter().any(|known| known == path))
}

fn verify_bundle(
    bundle: &serde_json::Value,
    name: &str,
    digest: &Sha256Hash,
    trust: &Trust,
) -> anyhow::Result<()> {
    let bundle = Bundle::from_json(&bundle.to_string()).context("bundle does not parse")?;
    let SignatureContent::DsseEnvelope(envelope) = &bundle.content else {
        bail!("bundle has no DSSE envelope");
    };
    if envelope.payload_type != IN_TOTO_PAYLOAD {
        bail!("payload type {} is not in-toto", envelope.payload_type);
    }
    let verifier = verifier()?;
    let mut errors = Vec::new();
    let verified = trust.signers.iter().find_map(|signer| {
        let policy = VerificationPolicy::new(IdentityMatcher::Uri(signer.clone()), OIDC_ISSUER);
        verifier
            .verify(digest, &bundle, &policy)
            .map_err(|e| errors.push(e.to_string()))
            .ok()
    });
    let Some(verified) = verified else {
        bail!("signature check failed: {}", errors.join("; "));
    };
    let claims = &verified
        .certificate()
        .context("verified bundle has no certificate")?
        .ci_claims;
    if !verified.tlog_verified() || !verified.certificate_verified() {
        bail!("transparency log or certificate chain was not verified");
    }
    if !claims_match(claims, trust) {
        bail!(
            "certificate was issued to {:?} at {:?}, not a release workflow on {}",
            claims.build_config_uri,
            claims.source_repository_ref,
            trust.reference
        );
    }
    let statement: serde_json::Value = serde_json::from_slice(envelope.payload.as_bytes())
        .context("signed payload is not JSON")?;
    if !statement_matches(&statement, name, &digest.to_hex(), trust) {
        bail!(
            "signed statement does not describe {name} from {}",
            trust.reference
        );
    }
    Ok(())
}

pub fn verify_provenance(
    api_body: &[u8],
    name: &str,
    sha256: &str,
    trust: &Trust,
) -> anyhow::Result<()> {
    let digest = Sha256Hash::from_hex(sha256).context("sha256 is not 64 hex digits")?;
    let list: serde_json::Value =
        serde_json::from_slice(api_body).context("attestation list is not JSON")?;
    let attestations = list["attestations"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut errors = Vec::new();
    for attestation in attestations {
        match verify_bundle(&attestation["bundle"], name, &digest, trust) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    bail!(
        "{name} {sha256} has no signed provenance from {} of {} ({} attestations: {})",
        trust.reference,
        trust.repository,
        attestations.len(),
        errors.join(" | ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const API_BODY: &[u8] = include_bytes!("../testdata/attestation-bulb-engine-0.1.63.json");
    const NAME: &str = "bulb-engine.exe";
    const SHA: &str = "cc976fe981ff1fae56beaab3fb96e8c6906bea051e33f135cb4387fc1b436f3f";

    const IDENTITY: ReleaseIdentity<'static> = ReleaseIdentity {
        repository: "https://github.com/proflyder/monorepo",
        reference: "refs/heads/develop",
        signer_workflows: &[".github/workflows/_native-publish.yml"],
        release_workflows: &[
            ".github/workflows/deploy-home.yml",
            ".github/workflows/deploy-services.yml",
        ],
    };

    fn verify(api_body: &[u8], name: &str, sha256: &str) -> anyhow::Result<()> {
        verify_provenance(api_body, name, sha256, &Trust::new(&IDENTITY)?)
    }

    fn edited(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut body: serde_json::Value = serde_json::from_slice(API_BODY).unwrap();
        edit(&mut body["attestations"][0]["bundle"]);
        serde_json::to_vec(&body).unwrap()
    }

    fn payload(body: &serde_json::Value) -> serde_json::Value {
        use base64::Engine;
        let raw = body["dsseEnvelope"]["payload"].as_str().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(raw)
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn set_payload(body: &mut serde_json::Value, statement: &serde_json::Value) {
        use base64::Engine;
        body["dsseEnvelope"]["payload"] = base64::engine::general_purpose::STANDARD
            .encode(statement.to_string())
            .into();
    }

    #[test]
    fn recorded_develop_attestation_verifies() {
        verify(API_BODY, NAME, SHA).unwrap();
    }

    #[test]
    fn tampered_payload_fails() {
        let body = edited(|bundle| {
            let mut statement = payload(bundle);
            statement["predicate"]["buildDefinition"]["externalParameters"]["workflow"]["path"] =
                ".github/workflows/deploy-services.yml".into();
            set_payload(bundle, &statement);
        });
        assert!(verify(&body, NAME, SHA).is_err());
    }

    #[test]
    fn forged_subject_for_another_file_fails() {
        let other = "0".repeat(64);
        let body = edited(|bundle| {
            let mut statement = payload(bundle);
            statement["subject"][0]["digest"]["sha256"] = other.clone().into();
            set_payload(bundle, &statement);
        });
        assert!(verify(&body, NAME, &other).is_err());
    }

    #[test]
    fn wrong_digest_fails() {
        assert!(verify(API_BODY, NAME, &"1".repeat(64)).is_err());
        assert!(verify(API_BODY, NAME, "not hex").is_err());
    }

    #[test]
    fn wrong_name_fails() {
        assert!(verify(API_BODY, "HomeKompLogon.dll", SHA).is_err());
    }

    #[test]
    fn missing_signature_fails() {
        let body = edited(|bundle| {
            bundle["dsseEnvelope"]["signatures"] = serde_json::json!([]);
        });
        assert!(verify(&body, NAME, SHA).is_err());
        let body = edited(|bundle| {
            let signature = bundle["dsseEnvelope"]["signatures"][0]["sig"]
                .as_str()
                .unwrap()
                .to_owned();
            let mut flipped = signature.into_bytes();
            flipped[10] = if flipped[10] == b'A' { b'B' } else { b'A' };
            bundle["dsseEnvelope"]["signatures"][0]["sig"] =
                String::from_utf8(flipped).unwrap().into();
        });
        assert!(verify(&body, NAME, SHA).is_err());
    }

    #[test]
    fn missing_tlog_entry_fails() {
        let body = edited(|bundle| {
            bundle["verificationMaterial"]["tlogEntries"] = serde_json::json!([]);
        });
        assert!(verify(&body, NAME, SHA).is_err());
    }

    #[test]
    fn signer_outside_develop_release_workflows_fails() {
        let ReleaseIdentity {
            repository,
            reference,
            ..
        } = IDENTITY;
        for signer in [
            format!("{repository}/.github/workflows/ci.yml@{reference}"),
            format!("{repository}/.github/workflows/_native-publish.yml@refs/pull/1/merge"),
            format!("{repository}/.github/workflows/deploy-home.yml@{reference}"),
        ] {
            let trust = Trust {
                signers: vec![signer.clone()],
                ..Trust::new(&IDENTITY).unwrap()
            };
            assert!(
                verify_provenance(API_BODY, NAME, SHA, &trust).is_err(),
                "{signer}"
            );
        }
    }

    #[test]
    fn build_config_outside_release_workflows_fails() {
        let ReleaseIdentity {
            repository,
            reference,
            ..
        } = IDENTITY;
        for config in [
            format!("{repository}/.github/workflows/ci.yml@{reference}"),
            format!("{repository}/.github/workflows/deploy-home.yml@refs/pull/1/merge"),
            format!("{repository}/.github/workflows/deploy-services.yml@{reference}"),
        ] {
            let trust = Trust {
                build_configs: vec![config.clone()],
                ..Trust::new(&IDENTITY).unwrap()
            };
            assert!(
                verify_provenance(API_BODY, NAME, SHA, &trust).is_err(),
                "{config}"
            );
        }
    }

    #[test]
    fn trust_covers_only_the_given_repository_and_reference() {
        let trust = Trust::new(&IDENTITY).unwrap();
        assert!(trust.signers.iter().chain(&trust.build_configs).all(|uri| {
            uri.starts_with(IDENTITY.repository) && uri.ends_with("@refs/heads/develop")
        }));
    }

    #[test]
    fn another_repository_or_reference_fails() {
        for identity in [
            ReleaseIdentity {
                repository: "https://github.com/example/other",
                ..IDENTITY
            },
            ReleaseIdentity {
                reference: "refs/heads/main",
                ..IDENTITY
            },
        ] {
            let trust = Trust::new(&identity).unwrap();
            assert!(verify_provenance(API_BODY, NAME, SHA, &trust).is_err());
        }
    }

    #[test]
    fn empty_or_partial_identity_is_refused() {
        for repository in [
            "",
            "https://",
            "https://github.com",
            "https://github.com/example",
            "https://github.com/proflyder/monorepo/",
            "http://github.com/proflyder/monorepo",
        ] {
            let identity = ReleaseIdentity {
                repository,
                ..IDENTITY
            };
            assert_eq!(
                Trust::new(&identity).unwrap_err(),
                IdentityError::Repository
            );
        }
        for reference in ["", "develop", "refs/heads/", "refs/pull/1/merge"] {
            let identity = ReleaseIdentity {
                reference,
                ..IDENTITY
            };
            assert_eq!(Trust::new(&identity).unwrap_err(), IdentityError::Reference);
        }
        for workflows in [
            &[][..],
            &[""][..],
            &[".github/workflows/"][..],
            &[".github/workflows/.yml"][..],
            &[".github/workflows/a.yml", ""][..],
            &["a.yml"][..],
            &[".github/workflows/a.yml@refs/heads/x.yml"][..],
        ] {
            let signers = ReleaseIdentity {
                signer_workflows: workflows,
                ..IDENTITY
            };
            assert_eq!(
                Trust::new(&signers).unwrap_err(),
                IdentityError::SignerWorkflows
            );
            let releases = ReleaseIdentity {
                release_workflows: workflows,
                ..IDENTITY
            };
            assert_eq!(
                Trust::new(&releases).unwrap_err(),
                IdentityError::ReleaseWorkflows
            );
        }
    }

    #[test]
    fn empty_or_broken_lists_fail() {
        assert!(verify(b"{\"attestations\": []}", NAME, SHA).is_err());
        assert!(verify(b"{}", NAME, SHA).is_err());
        assert!(verify(b"not json", NAME, SHA).is_err());
    }
}
