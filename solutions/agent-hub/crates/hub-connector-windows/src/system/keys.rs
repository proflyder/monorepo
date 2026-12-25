use std::path::Path;

use hub_connector::keys::ClientKeys;
use hub_identity::signer::{KeyStore, SignerError};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

use super::hello::WindowsHello;
use super::tpm::TpmKey;
use crate::approval::{ApprovalKeys, HelloApproval};
use crate::credential::CredentialStore;

pub struct DeviceKeys {
    approval: ApprovalKeys<WindowsHello>,
}

impl DeviceKeys {
    pub fn new(directory: &Path) -> Self {
        Self {
            approval: ApprovalKeys::new(WindowsHello, CredentialStore::new(directory)),
        }
    }
}

impl KeyStore for DeviceKeys {
    type Channel = TpmKey;
    type Approval = HelloApproval<WindowsHello>;

    fn channel(&self) -> Result<TpmKey, SignerError> {
        TpmKey::open_or_create()
    }

    fn approval(&self) -> Result<Self::Approval, SignerError> {
        self.approval.current()
    }
}

impl ClientKeys for DeviceKeys {
    async fn create_approval(&self) -> Result<Self::Approval, SignerError> {
        let mut challenge = [0; 32];
        unsafe {
            BCryptGenRandom(
                Some(BCRYPT_ALG_HANDLE::default()),
                &mut challenge,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        }
        .ok()
        .map_err(|_| SignerError::Unavailable)?;
        self.approval.create(challenge).await
    }
}
