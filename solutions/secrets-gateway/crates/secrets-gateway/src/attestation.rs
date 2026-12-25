pub use android_attestation::{Attestation, Error, Roots};
use android_attestation::{Requirement, UserAuthentication, decode_chain};

pub fn verify(
    chain: &[String],
    challenge: &str,
    public_key_der: &[u8],
    roots: &Roots,
    now_unix: u64,
) -> Result<Attestation, Error> {
    let requirement = Requirement {
        challenge: challenge.as_bytes(),
        public_key_der,
        user_authentication: UserAuthentication::Required,
    };
    android_attestation::verify(&decode_chain(chain)?, &requirement, roots, now_unix)
}
