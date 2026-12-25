use std::path::Path;

use hub_identity::signer::{Signer, SignerError};
use hub_protocol::key::PublicKey;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey as _;
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the relay key file does not hold a P-256 key in PKCS#8 PEM form")]
pub struct RelayKeyError;

pub struct RelayKey {
    signing: SigningKey,
    public: PublicKey,
}

impl RelayKey {
    pub fn from_file(path: &Path) -> Result<Self, RelayKeyError> {
        let der = PrivatePkcs8KeyDer::from_pem_file(path).map_err(|_| RelayKeyError)?;
        Self::from_der(&der)
    }

    pub fn from_pem(pem: &[u8]) -> Result<Self, RelayKeyError> {
        let der = PrivatePkcs8KeyDer::from_pem_slice(pem).map_err(|_| RelayKeyError)?;
        Self::from_der(&der)
    }

    fn from_der(der: &PrivatePkcs8KeyDer<'_>) -> Result<Self, RelayKeyError> {
        let signing =
            SigningKey::from_pkcs8_der(der.secret_pkcs8_der()).map_err(|_| RelayKeyError)?;
        let public =
            PublicKey::from_verifying(*signing.verifying_key()).map_err(|_| RelayKeyError)?;
        Ok(Self { signing, public })
    }
}

impl Signer for RelayKey {
    fn public_key(&self) -> &PublicKey {
        &self.public
    }

    fn sign_der(&self, message: &[u8]) -> Result<Vec<u8>, SignerError> {
        let signature: Signature = self
            .signing
            .try_sign(message)
            .map_err(|_| SignerError::Unavailable)?;
        Ok(signature.to_der().as_bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use data_encoding::BASE64;
    use p256::pkcs8::EncodePrivateKey as _;

    use super::*;

    fn pem(der: &[u8]) -> String {
        let label = "PRIVATE KEY";
        let body = BASE64.encode(der);
        format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n")
    }

    #[test]
    fn a_pkcs8_key_is_read_and_signs() {
        let signing = SigningKey::from_slice(&[5; 32]).expect("scalar");
        let der = signing.to_pkcs8_der().expect("der");
        let key = RelayKey::from_pem(pem(der.as_bytes()).as_bytes()).expect("key");
        assert_eq!(key.public_key().verifying(), signing.verifying_key());
        assert!(key.sign_der(b"message").is_ok());
    }

    #[test]
    fn a_file_without_a_p256_key_is_refused() {
        for text in [String::new(), pem(&[0; 3])] {
            assert!(RelayKey::from_pem(text.as_bytes()).is_err());
        }
    }
}
