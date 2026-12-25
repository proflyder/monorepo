use std::path::Path;

use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _};
use zeroize::Zeroizing;

use hub_protocol::key::PublicKey;

use crate::entropy::{Entropy, NoEntropy, random};
use crate::file::{FileError, create_private, read_private};
use crate::signer::{Signer, SignerError};

const MAX_KEY_FILE_BYTES: u64 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum NodeKeyError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Entropy(#[from] NoEntropy),
    #[error("the node key file holds no P-256 private key")]
    Format,
}

pub struct FileNodeKey {
    signing: SigningKey,
    public: PublicKey,
}

impl std::fmt::Debug for FileNodeKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FileNodeKey")
            .field("public", &self.public.digest())
            .finish_non_exhaustive()
    }
}

impl FileNodeKey {
    pub fn create(path: &Path, entropy: &dyn Entropy) -> Result<Self, NodeKeyError> {
        let secret = Zeroizing::new(random::<32>(entropy)?);
        let signing = SigningKey::from_slice(&secret[..]).map_err(|_| NoEntropy)?;
        let encoded = signing.to_pkcs8_der().map_err(|_| NodeKeyError::Format)?;
        create_private(path, encoded.as_bytes())?;
        Self::from_signing(signing)
    }

    pub fn load(path: &Path) -> Result<Self, NodeKeyError> {
        let encoded = Zeroizing::new(read_private(path, MAX_KEY_FILE_BYTES)?);
        let signing = SigningKey::from_pkcs8_der(&encoded).map_err(|_| NodeKeyError::Format)?;
        Self::from_signing(signing)
    }

    fn from_signing(signing: SigningKey) -> Result<Self, NodeKeyError> {
        let public = PublicKey::from_verifying(*signing.verifying_key())
            .map_err(|_| NodeKeyError::Format)?;
        Ok(Self { signing, public })
    }
}

impl Signer for FileNodeKey {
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
