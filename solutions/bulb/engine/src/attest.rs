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
pub const SOURCE_REPOSITORY: &str = "https://github.com/proflyder/monorepo";
pub const RELEASE_REF: &str = "refs/heads/develop";
pub const RELEASE_WORKFLOWS: &[&str] = &[
    ".github/workflows/deploy-home.yml",
    ".github/workflows/deploy-services.yml",
];
pub const SIGNER_WORKFLOWS: &[&str] = &[".github/workflows/_native-publish.yml"];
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

pub struct Trust {
    pub signers: Vec<String>,
    pub build_configs: Vec<String>,
}

fn at_release_ref(workflows: &[&str]) -> Vec<String> {
    workflows
        .iter()
        .map(|workflow| format!("{SOURCE_REPOSITORY}/{workflow}@{RELEASE_REF}"))
        .collect()
}

impl Trust {
    #[must_use]
    pub fn release() -> Self {
        Self {
            signers: at_release_ref(SIGNER_WORKFLOWS),
            build_configs: at_release_ref(RELEASE_WORKFLOWS),
        }
    }
}

fn claims_match(claims: &FulcioCiClaims, trust: &Trust) -> bool {
    claims.source_repository_uri.as_deref() == Some(SOURCE_REPOSITORY)
        && claims.source_repository_ref.as_deref() == Some(RELEASE_REF)
        && claims
            .build_config_uri
            .as_ref()
            .is_some_and(|uri| trust.build_configs.contains(uri))
}

fn statement_matches(statement: &serde_json::Value, name: &str, sha256: &str) -> bool {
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
        && workflow["repository"] == SOURCE_REPOSITORY
        && workflow["ref"] == RELEASE_REF
        && workflow["path"]
            .as_str()
            .is_some_and(|path| RELEASE_WORKFLOWS.contains(&path))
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
            "certificate was issued to {:?} at {:?}, not a release workflow on {RELEASE_REF}",
            claims.build_config_uri,
            claims.source_repository_ref
        );
    }
    let statement: serde_json::Value = serde_json::from_slice(envelope.payload.as_bytes())
        .context("signed payload is not JSON")?;
    if !statement_matches(&statement, name, &digest.to_hex()) {
        bail!("signed statement does not describe {name} from {RELEASE_REF}");
    }
    Ok(())
}

fn verify_against(api_body: &[u8], name: &str, sha256: &str, trust: &Trust) -> anyhow::Result<()> {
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
        "{name} {sha256} has no signed provenance from {RELEASE_REF} of {SOURCE_REPOSITORY} ({} attestations: {})",
        attestations.len(),
        errors.join(" | ")
    )
}

pub fn verify_provenance(api_body: &[u8], name: &str, sha256: &str) -> anyhow::Result<()> {
    verify_against(api_body, name, sha256, &Trust::release())
}

#[cfg(test)]
mod tests {
    use super::*;

    const API_BODY: &[u8] = include_bytes!("../testdata/attestation-bulb-engine-0.1.63.json");
    const NAME: &str = "bulb-engine.exe";
    const SHA: &str = "cc976fe981ff1fae56beaab3fb96e8c6906bea051e33f135cb4387fc1b436f3f";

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
        verify_provenance(API_BODY, NAME, SHA).unwrap();
    }

    #[test]
    fn tampered_payload_fails() {
        let body = edited(|bundle| {
            let mut statement = payload(bundle);
            statement["predicate"]["buildDefinition"]["externalParameters"]["workflow"]["path"] =
                ".github/workflows/deploy-services.yml".into();
            set_payload(bundle, &statement);
        });
        assert!(verify_provenance(&body, NAME, SHA).is_err());
    }

    #[test]
    fn forged_subject_for_another_file_fails() {
        let other = "0".repeat(64);
        let body = edited(|bundle| {
            let mut statement = payload(bundle);
            statement["subject"][0]["digest"]["sha256"] = other.clone().into();
            set_payload(bundle, &statement);
        });
        assert!(verify_provenance(&body, NAME, &other).is_err());
    }

    #[test]
    fn wrong_digest_fails() {
        assert!(verify_provenance(API_BODY, NAME, &"1".repeat(64)).is_err());
        assert!(verify_provenance(API_BODY, NAME, "not hex").is_err());
    }

    #[test]
    fn wrong_name_fails() {
        assert!(verify_provenance(API_BODY, "HomeKompLogon.dll", SHA).is_err());
    }

    #[test]
    fn missing_signature_fails() {
        let body = edited(|bundle| {
            bundle["dsseEnvelope"]["signatures"] = serde_json::json!([]);
        });
        assert!(verify_provenance(&body, NAME, SHA).is_err());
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
        assert!(verify_provenance(&body, NAME, SHA).is_err());
    }

    #[test]
    fn missing_tlog_entry_fails() {
        let body = edited(|bundle| {
            bundle["verificationMaterial"]["tlogEntries"] = serde_json::json!([]);
        });
        assert!(verify_provenance(&body, NAME, SHA).is_err());
    }

    #[test]
    fn signer_outside_develop_release_workflows_fails() {
        for signer in [
            format!("{SOURCE_REPOSITORY}/.github/workflows/ci.yml@{RELEASE_REF}"),
            format!("{SOURCE_REPOSITORY}/.github/workflows/_native-publish.yml@refs/pull/1/merge"),
            format!("{SOURCE_REPOSITORY}/.github/workflows/deploy-home.yml@{RELEASE_REF}"),
        ] {
            let trust = Trust {
                signers: vec![signer.clone()],
                ..Trust::release()
            };
            assert!(
                verify_against(API_BODY, NAME, SHA, &trust).is_err(),
                "{signer}"
            );
        }
    }

    #[test]
    fn build_config_outside_release_workflows_fails() {
        for config in [
            format!("{SOURCE_REPOSITORY}/.github/workflows/ci.yml@{RELEASE_REF}"),
            format!("{SOURCE_REPOSITORY}/.github/workflows/deploy-home.yml@refs/pull/1/merge"),
            format!("{SOURCE_REPOSITORY}/.github/workflows/deploy-services.yml@{RELEASE_REF}"),
        ] {
            let trust = Trust {
                build_configs: vec![config.clone()],
                ..Trust::release()
            };
            assert!(
                verify_against(API_BODY, NAME, SHA, &trust).is_err(),
                "{config}"
            );
        }
    }

    #[test]
    fn release_trust_is_pinned_to_develop() {
        let trust = Trust::release();
        assert!(
            trust
                .signers
                .iter()
                .chain(&trust.build_configs)
                .all(|uri| uri.starts_with(SOURCE_REPOSITORY)
                    && uri.ends_with("@refs/heads/develop"))
        );
    }

    #[test]
    fn empty_or_broken_lists_fail() {
        assert!(verify_provenance(b"{\"attestations\": []}", NAME, SHA).is_err());
        assert!(verify_provenance(b"{}", NAME, SHA).is_err());
        assert!(verify_provenance(b"not json", NAME, SHA).is_err());
    }
}
