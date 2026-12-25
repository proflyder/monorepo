use hub_identity::approval::{ApprovalKey, webauthn_challenge};
use hub_identity::signer::{ApprovalSigner, KeyStore, Signer, SignerError};
use hub_protocol::channel::{SignedEnvelope, WebAuthnAssertion};
use hub_protocol::contract::{GRANT_PAYLOAD_TYPE, WEBAUTHN_ORIGIN, WEBAUTHN_RP_ID};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::key::PublicKey;
use hub_protocol::statement::GrantTerms;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use sha2::{Digest as _, Sha256};

const USER_PRESENT_AND_VERIFIED: u8 = 0b0000_0101;

#[derive(Clone)]
pub struct TestSigner {
    key: SigningKey,
    public: PublicKey,
}

#[must_use]
pub fn signer(seed: u8) -> TestSigner {
    let key = SigningKey::from_slice(&[seed; 32]).expect("a seed between 1 and 254");
    let public = PublicKey::from_verifying(*key.verifying_key()).expect("public key");
    TestSigner { key, public }
}

impl Signer for TestSigner {
    fn public_key(&self) -> &PublicKey {
        &self.public
    }

    fn sign_der(&self, message: &[u8]) -> Result<Vec<u8>, SignerError> {
        let signature: Signature = self.key.sign(message);
        Ok(signature.to_der().as_bytes().to_vec())
    }
}

#[derive(Clone)]
pub struct TestApproval {
    signer: TestSigner,
    key: ApprovalKey,
}

impl TestApproval {
    #[must_use]
    pub fn ecdsa(seed: u8) -> Self {
        let signer = signer(seed);
        let key = ApprovalKey::Ecdsa(signer.public.clone());
        Self { signer, key }
    }

    #[must_use]
    pub fn webauthn(seed: u8) -> Self {
        let signer = signer(seed);
        let key = ApprovalKey::WebAuthn(signer.public.clone());
        Self { signer, key }
    }

    pub fn sign(&self, payload_type: &str, payload: &[u8]) -> Result<SignedEnvelope, SignerError> {
        let signed = pre_authentication_encoding(payload_type, payload);
        let signature = match self.key {
            ApprovalKey::Ecdsa(_) => {
                hub_protocol::channel::signed_envelope::Signature::EcdsaP256Der(
                    self.signer.sign_der(&signed)?,
                )
            }
            ApprovalKey::WebAuthn(_) => self.assertion(&signed, USER_PRESENT_AND_VERIFIED)?.into(),
        };
        Ok(SignedEnvelope {
            payload_type: payload_type.to_owned(),
            payload: payload.to_vec(),
            signature: Some(signature),
            ..SignedEnvelope::default()
        })
    }

    pub fn assertion(&self, signed: &[u8], flags: u8) -> Result<WebAuthnAssertion, SignerError> {
        let challenge = data_encoding::BASE64URL_NOPAD.encode(&webauthn_challenge(signed));
        let client_data_json = format!(
            r#"{{"type":"webauthn.get","challenge":"{challenge}","origin":"{WEBAUTHN_ORIGIN}","crossOrigin":false}}"#
        )
        .into_bytes();
        let mut authenticator_data = Sha256::digest(WEBAUTHN_RP_ID).to_vec();
        authenticator_data.extend_from_slice(&[flags, 0, 0, 0, 0]);
        let message = [
            &authenticator_data[..],
            &Sha256::digest(&client_data_json)[..],
        ]
        .concat();
        Ok(WebAuthnAssertion {
            signature_der: self.signer.sign_der(&message)?,
            authenticator_data,
            client_data_json,
            ..WebAuthnAssertion::default()
        })
    }
}

impl ApprovalSigner for TestApproval {
    fn key(&self) -> &ApprovalKey {
        &self.key
    }

    async fn approve(&self, terms: &GrantTerms) -> Result<SignedEnvelope, SignerError> {
        let payload = terms.encode().map_err(|_| SignerError::Unavailable)?;
        self.sign(GRANT_PAYLOAD_TYPE, &payload)
    }
}

#[derive(Clone)]
pub struct TestKeyStore {
    pub channel: TestSigner,
    pub approval: Option<TestApproval>,
}

impl KeyStore for TestKeyStore {
    type Channel = TestSigner;
    type Approval = TestApproval;

    fn channel(&self) -> Result<TestSigner, SignerError> {
        Ok(self.channel.clone())
    }

    fn approval(&self) -> Result<TestApproval, SignerError> {
        self.approval.clone().ok_or(SignerError::Invalidated)
    }
}
