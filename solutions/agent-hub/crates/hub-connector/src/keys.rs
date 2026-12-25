use hub_identity::signer::{KeyStore, SignerError};

pub trait ClientKeys: KeyStore {
    fn create_approval(&self) -> impl Future<Output = Result<Self::Approval, SignerError>> + Send;
}
