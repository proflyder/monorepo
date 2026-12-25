use hub_protocol::channel::SignedEnvelope;
use hub_protocol::key::PublicKey;
use hub_protocol::statement::GrantTerms;

use crate::approval::ApprovalKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignerError {
    #[error("the user did not confirm")]
    Cancelled,
    #[error("the key was invalidated and has to be replaced")]
    Invalidated,
    #[error("the key cannot be used")]
    Unavailable,
}

pub trait Signer: Send + Sync + 'static {
    fn public_key(&self) -> &PublicKey;

    fn sign_der(&self, message: &[u8]) -> Result<Vec<u8>, SignerError>;
}

pub trait ApprovalSigner: Send + Sync + 'static {
    fn key(&self) -> &ApprovalKey;

    fn approve(
        &self,
        terms: &GrantTerms,
    ) -> impl Future<Output = Result<SignedEnvelope, SignerError>> + Send;
}

pub trait KeyStore: Send + Sync + 'static {
    type Channel: Signer;
    type Approval: ApprovalSigner;

    fn channel(&self) -> Result<Self::Channel, SignerError>;

    fn approval(&self) -> Result<Self::Approval, SignerError>;
}
