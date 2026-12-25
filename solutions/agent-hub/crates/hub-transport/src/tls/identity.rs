use std::fmt;
use std::sync::Arc;

use hub_identity::signer::Signer;
use hub_protocol::key::PublicKey;
use rcgen::{CertificateParams, DistinguishedName, DnType, PKCS_ECDSA_P256_SHA256, PublicKeyData};
use rustls::sign::{CertifiedKey, SigningKey};
use rustls::{OtherError, SignatureAlgorithm, SignatureScheme};

const POINT_BYTES: usize = 65;
const SUBJECT: &str = "hub.internal";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the key cannot be used for TLS")]
pub struct IdentityError;

#[derive(Clone, Debug)]
pub struct TlsIdentity {
    certified: Arc<CertifiedKey>,
}

impl TlsIdentity {
    pub fn new<S: Signer>(signer: Arc<S>) -> Result<Self, IdentityError> {
        let key = TlsKey(signer);
        let mut subject = DistinguishedName::new();
        subject.push(DnType::CommonName, SUBJECT);
        let mut parameters = CertificateParams::default();
        parameters.distinguished_name = subject;
        let certificate = parameters.self_signed(&key).map_err(|_| IdentityError)?;
        Ok(Self {
            certified: Arc::new(CertifiedKey::new(
                vec![certificate.der().clone()],
                Arc::new(key),
            )),
        })
    }

    pub(super) fn certified(&self) -> Arc<CertifiedKey> {
        self.certified.clone()
    }
}

struct TlsKey<S>(Arc<S>);

impl<S: Signer> TlsKey<S> {
    fn public(&self) -> &PublicKey {
        self.0.public_key()
    }
}

impl<S> Clone for TlsKey<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S> fmt::Debug for TlsKey<S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("TlsKey").finish_non_exhaustive()
    }
}

impl<S: Signer> PublicKeyData for TlsKey<S> {
    fn der_bytes(&self) -> &[u8] {
        let spki = self.public().spki();
        &spki[spki.len() - POINT_BYTES..]
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &PKCS_ECDSA_P256_SHA256
    }
}

impl<S: Signer> rcgen::SigningKey for TlsKey<S> {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        self.0
            .sign_der(message)
            .map_err(|_| rcgen::Error::RemoteKeyError)
    }
}

impl<S: Signer> SigningKey for TlsKey<S> {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn rustls::sign::Signer>> {
        offered
            .contains(&SignatureScheme::ECDSA_NISTP256_SHA256)
            .then(|| Box::new(self.clone()) as Box<dyn rustls::sign::Signer>)
    }

    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::ECDSA
    }
}

impl<S: Signer> rustls::sign::Signer for TlsKey<S> {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        self.0
            .sign_der(message)
            .map_err(|error| rustls::Error::Other(OtherError(Arc::new(error))))
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ECDSA_NISTP256_SHA256
    }
}
