use std::sync::Arc;

use hub_identity::approval::{ApprovalKey, verify, webauthn_challenge};
use hub_identity::signer::{ApprovalSigner, SignerError};
use hub_protocol::channel::{SignedEnvelope, WebAuthnAssertion};
use hub_protocol::contract::GRANT_PAYLOAD_TYPE;
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::statement::GrantTerms;

use crate::credential::{Ceremony, Credential, CredentialStore, client_data, registered};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assertion {
    pub authenticator_data: Vec<u8>,
    pub signature_der: Vec<u8>,
}

pub trait Authenticator: Send + Sync + 'static {
    fn create(&self, client_data: &[u8]) -> Result<Vec<u8>, SignerError>;

    fn assert(&self, credential_id: &[u8], client_data: &[u8]) -> Result<Assertion, SignerError>;
}

pub struct HelloApproval<A> {
    authenticator: Arc<A>,
    credential: Credential,
    key: ApprovalKey,
}

impl<A: Authenticator> HelloApproval<A> {
    fn new(authenticator: Arc<A>, credential: Credential) -> Self {
        Self {
            key: ApprovalKey::WebAuthn(credential.key.clone()),
            authenticator,
            credential,
        }
    }
}

impl<A: Authenticator> ApprovalSigner for HelloApproval<A> {
    fn key(&self) -> &ApprovalKey {
        &self.key
    }

    async fn approve(&self, terms: &GrantTerms) -> Result<SignedEnvelope, SignerError> {
        let payload = terms.encode().map_err(|_| SignerError::Unavailable)?;
        let signed = pre_authentication_encoding(GRANT_PAYLOAD_TYPE, &payload);
        let client_data_json = client_data(Ceremony::Get, &webauthn_challenge(&signed));
        let (authenticator, id, data) = (
            self.authenticator.clone(),
            self.credential.id.clone(),
            client_data_json.clone(),
        );
        let assertion = blocking(move || authenticator.assert(&id, &data)).await?;
        let envelope = SignedEnvelope {
            payload_type: GRANT_PAYLOAD_TYPE.to_owned(),
            signature: Some(
                WebAuthnAssertion {
                    authenticator_data: assertion.authenticator_data,
                    client_data_json,
                    signature_der: assertion.signature_der,
                    ..WebAuthnAssertion::default()
                }
                .into(),
            ),
            payload,
            ..SignedEnvelope::default()
        };
        if let Err(error) = verify(&envelope, &envelope.payload, &self.key) {
            tracing::warn!(%error, "Windows Hello gave an unusable confirmation");
            return Err(SignerError::Unavailable);
        }
        Ok(envelope)
    }
}

pub struct ApprovalKeys<A> {
    authenticator: Arc<A>,
    store: CredentialStore,
}

impl<A: Authenticator> ApprovalKeys<A> {
    #[must_use]
    pub fn new(authenticator: A, store: CredentialStore) -> Self {
        Self {
            authenticator: Arc::new(authenticator),
            store,
        }
    }

    pub fn current(&self) -> Result<HelloApproval<A>, SignerError> {
        let credential = self.store.load().map_err(|error| {
            tracing::warn!(%error, "no approval key");
            SignerError::Unavailable
        })?;
        credential
            .map(|credential| HelloApproval::new(self.authenticator.clone(), credential))
            .ok_or(SignerError::Invalidated)
    }

    pub async fn create(&self, challenge: [u8; 32]) -> Result<HelloApproval<A>, SignerError> {
        let authenticator = self.authenticator.clone();
        let data = client_data(Ceremony::Create, &challenge);
        let created = blocking(move || authenticator.create(&data)).await?;
        let stored = registered(&created).and_then(|credential| {
            self.store.save(&credential)?;
            Ok(credential)
        });
        let credential = stored.map_err(|error| {
            tracing::warn!(%error, "no approval key was created");
            SignerError::Unavailable
        })?;
        Ok(HelloApproval::new(self.authenticator.clone(), credential))
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SignerError> + Send + 'static,
) -> Result<T, SignerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| SignerError::Unavailable)?
}

#[cfg(test)]
mod tests {
    use hub_identity::signer::Signer as _;
    use hub_protocol::contract::WEBAUTHN_RP_ID;
    use hub_testing::{TestSigner, fixtures, signer};
    use sha2::{Digest as _, Sha256};

    use super::*;

    struct Software {
        key: TestSigner,
        flags: u8,
        answer: Option<SignerError>,
    }

    impl Software {
        fn new(flags: u8) -> Self {
            Self {
                key: signer(5),
                flags,
                answer: None,
            }
        }
    }

    impl Authenticator for Software {
        fn create(&self, _: &[u8]) -> Result<Vec<u8>, SignerError> {
            let spki = self.key.public_key().spki();
            let point = &spki[spki.len() - 64..];
            Ok([
                &Sha256::digest(WEBAUTHN_RP_ID)[..],
                &[self.flags | 0x40],
                &[0; 20],
                &[0, 1, 7],
                &[0xa5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 0x20],
                &point[..32],
                &[0x22, 0x58, 0x20],
                &point[32..],
            ]
            .concat())
        }

        fn assert(&self, id: &[u8], client_data: &[u8]) -> Result<Assertion, SignerError> {
            assert_eq!(id, [7]);
            if let Some(error) = self.answer {
                return Err(error);
            }
            let authenticator_data = [
                &Sha256::digest(WEBAUTHN_RP_ID)[..],
                &[self.flags, 0, 0, 0, 1],
            ]
            .concat();
            let message = [&authenticator_data[..], &Sha256::digest(client_data)[..]].concat();
            Ok(Assertion {
                signature_der: self.key.sign_der(&message)?,
                authenticator_data,
            })
        }
    }

    fn keys(directory: &tempfile::TempDir, software: Software) -> ApprovalKeys<Software> {
        ApprovalKeys::new(software, CredentialStore::new(directory.path()))
    }

    #[tokio::test]
    async fn the_confirmation_is_the_form_the_guard_verifies() {
        let directory = tempfile::tempdir().expect("directory");
        let keys = keys(&directory, Software::new(5));
        assert_eq!(keys.current().err(), Some(SignerError::Invalidated));
        keys.create([1; 32]).await.expect("created");
        let approval = keys.current().expect("stored");
        let terms = fixtures::terms();
        let envelope = approval.approve(&terms).await.expect("envelope");
        let verified = verify(&envelope, &fixtures::statement(), approval.key());
        assert_eq!(verified, Ok(terms));
    }

    #[tokio::test]
    async fn a_confirmation_without_verification_or_by_a_synced_key_is_not_sent() {
        let directory = tempfile::tempdir().expect("directory");
        keys(&directory, Software::new(5))
            .create([1; 32])
            .await
            .expect("created");
        for flags in [1, 4, 0x0d] {
            let approval = keys(&directory, Software::new(flags))
                .current()
                .expect("stored");
            let result = approval.approve(&fixtures::terms()).await;
            assert_eq!(result.err(), Some(SignerError::Unavailable), "{flags}");
        }
    }

    #[tokio::test]
    async fn a_synced_key_is_never_stored() {
        let directory = tempfile::tempdir().expect("directory");
        let keys = keys(&directory, Software::new(0x0d));
        let created = keys.create([1; 32]).await;
        assert_eq!(created.err(), Some(SignerError::Unavailable));
        assert_eq!(keys.current().err(), Some(SignerError::Invalidated));
    }

    #[tokio::test]
    async fn the_reason_of_a_refusal_survives() {
        let directory = tempfile::tempdir().expect("directory");
        for reason in [SignerError::Cancelled, SignerError::Invalidated] {
            let software = Software {
                answer: Some(reason),
                ..Software::new(5)
            };
            let keys = keys(&directory, software);
            let approval = keys.create([1; 32]).await.expect("created");
            let result = approval.approve(&fixtures::terms()).await;
            assert_eq!(result.err(), Some(reason));
        }
    }
}
