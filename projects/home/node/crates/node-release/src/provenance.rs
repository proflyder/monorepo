use release_provenance::{IdentityError, ReleaseIdentity, Trust, verify_provenance};

pub const RELEASE: ReleaseIdentity<'static> = ReleaseIdentity {
    repository: "https://github.com/proflyder/monorepo",
    reference: "refs/heads/develop",
    signer_workflows: &[".github/workflows/_native-publish.yml"],
    release_workflows: &[
        ".github/workflows/deploy-home.yml",
        ".github/workflows/deploy-services.yml",
    ],
};

pub trait Provenance {
    fn check(&self, name: &str, sha256: &str, attestation: &[u8]) -> anyhow::Result<()>;
}

pub struct SignedRelease(Trust);

impl SignedRelease {
    pub fn new(identity: &ReleaseIdentity<'_>) -> Result<Self, IdentityError> {
        Trust::new(identity).map(Self)
    }
}

impl Provenance for SignedRelease {
    fn check(&self, name: &str, sha256: &str, attestation: &[u8]) -> anyhow::Result<()> {
        verify_provenance(attestation, name, sha256, &self.0)
    }
}
