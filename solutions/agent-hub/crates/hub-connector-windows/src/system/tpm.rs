use hub_identity::signer::{Signer, SignerError};
use hub_protocol::key::PublicKey;
use sha2::{Digest as _, Sha256};
use windows::Win32::Foundation::NTE_BAD_KEYSET;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCPUBLIC_BLOB, CERT_KEY_SPEC, MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_ALLOW_EXPORT_FLAG,
    NCRYPT_ALLOW_PLAINTEXT_EXPORT_FLAG, NCRYPT_ECDSA_P256_ALGORITHM, NCRYPT_EXPORT_POLICY_PROPERTY,
    NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCRYPT_SILENT_FLAG,
    NCryptCreatePersistedKey, NCryptExportKey, NCryptFinalizeKey, NCryptFreeObject,
    NCryptGetProperty, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSignHash,
};
use windows::Win32::Security::OBJECT_SECURITY_INFORMATION;
use windows::core::{Error, PCWSTR, w};

use crate::ecc::{from_key_blob, signature_der};

const KEY_NAME: PCWSTR = w!("AgentHubChannelKey");
const SIGNATURE_BYTES: usize = 64;
const BLOB_BYTES: usize = 128;

struct Object(NCRYPT_HANDLE);

impl Drop for Object {
    fn drop(&mut self) {
        if let Err(error) = unsafe { NCryptFreeObject(self.0) } {
            tracing::debug!(%error, "a key handle was not closed");
        }
    }
}

pub struct TpmKey {
    key: Object,
    public: PublicKey,
}

impl TpmKey {
    pub fn open_or_create() -> Result<Self, SignerError> {
        let provider = provider().map_err(|error| unavailable(&error))?;
        let key = match open(&provider) {
            Err(error) if error.code() == NTE_BAD_KEYSET => create(&provider),
            other => other,
        }
        .map_err(|error| unavailable(&error))?;
        let policy = export_policy(&key).map_err(|error| unavailable(&error))?;
        if policy & (NCRYPT_ALLOW_EXPORT_FLAG | NCRYPT_ALLOW_PLAINTEXT_EXPORT_FLAG) != 0 {
            tracing::error!("the channel key can be exported and is not used");
            return Err(SignerError::Unavailable);
        }
        let public = public_key(&key)
            .map_err(|error| unavailable(&error))?
            .ok_or(SignerError::Unavailable)?;
        Ok(Self { key, public })
    }
}

impl Signer for TpmKey {
    fn public_key(&self) -> &PublicKey {
        &self.public
    }

    fn sign_der(&self, message: &[u8]) -> Result<Vec<u8>, SignerError> {
        let mut signature = [0; SIGNATURE_BYTES];
        let mut length = 0;
        unsafe {
            NCryptSignHash(
                handle(&self.key),
                None,
                &Sha256::digest(message),
                Some(&mut signature),
                &raw mut length,
                NCRYPT_SILENT_FLAG,
            )
        }
        .map_err(|error| unavailable(&error))?;
        signature
            .get(..length as usize)
            .and_then(signature_der)
            .ok_or(SignerError::Unavailable)
    }
}

fn unavailable(error: &Error) -> SignerError {
    tracing::error!(%error, "the TPM cannot be used");
    SignerError::Unavailable
}

const fn handle(key: &Object) -> NCRYPT_KEY_HANDLE {
    NCRYPT_KEY_HANDLE(key.0.0)
}

fn provider() -> Result<Object, Error> {
    let mut provider = NCRYPT_PROV_HANDLE::default();
    unsafe { NCryptOpenStorageProvider(&raw mut provider, MS_PLATFORM_CRYPTO_PROVIDER, 0) }?;
    Ok(Object(NCRYPT_HANDLE(provider.0)))
}

fn open(provider: &Object) -> Result<Object, Error> {
    let mut key = NCRYPT_KEY_HANDLE::default();
    unsafe {
        NCryptOpenKey(
            NCRYPT_PROV_HANDLE(provider.0.0),
            &raw mut key,
            KEY_NAME,
            CERT_KEY_SPEC(0),
            NCRYPT_SILENT_FLAG,
        )
    }?;
    Ok(Object(NCRYPT_HANDLE(key.0)))
}

fn create(provider: &Object) -> Result<Object, Error> {
    let mut key = NCRYPT_KEY_HANDLE::default();
    unsafe {
        NCryptCreatePersistedKey(
            NCRYPT_PROV_HANDLE(provider.0.0),
            &raw mut key,
            NCRYPT_ECDSA_P256_ALGORITHM,
            KEY_NAME,
            CERT_KEY_SPEC(0),
            NCRYPT_FLAGS(0),
        )
    }?;
    let key = Object(NCRYPT_HANDLE(key.0));
    unsafe { NCryptFinalizeKey(handle(&key), NCRYPT_SILENT_FLAG) }?;
    Ok(key)
}

fn export_policy(key: &Object) -> Result<u32, Error> {
    let mut policy = [0; 4];
    let mut length = 0;
    unsafe {
        NCryptGetProperty(
            key.0,
            NCRYPT_EXPORT_POLICY_PROPERTY,
            Some(&mut policy),
            &raw mut length,
            OBJECT_SECURITY_INFORMATION(NCRYPT_SILENT_FLAG.0),
        )
    }?;
    Ok(u32::from_ne_bytes(policy))
}

fn public_key(key: &Object) -> Result<Option<PublicKey>, Error> {
    let mut blob = [0; BLOB_BYTES];
    let mut length = 0;
    unsafe {
        NCryptExportKey(
            handle(key),
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            None,
            Some(&mut blob),
            &raw mut length,
            NCRYPT_SILENT_FLAG,
        )
    }?;
    Ok(blob.get(..length as usize).and_then(from_key_blob))
}
