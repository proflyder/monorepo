pub mod account;
pub mod approval;
pub mod attestation;
pub mod entropy;
pub mod file;
pub mod join;
pub mod node_key;
pub mod signer;

use p256::ecdsa::Signature;
use p256::ecdsa::signature::Verifier as _;

use hub_protocol::key::PublicKey;

fn verifies(key: &PublicKey, message: &[u8], signature_der: &[u8]) -> bool {
    Signature::from_der(signature_der)
        .is_ok_and(|signature| key.verifying().verify(message, &signature).is_ok())
}
