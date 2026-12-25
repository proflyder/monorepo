use hub_identity::signer::SignerError;
use hub_protocol::contract::WEBAUTHN_RP_ID;
use windows::Win32::Foundation::{ERROR_CANCELLED, NTE_NOT_FOUND, NTE_USER_CANCELLED};
use windows::Win32::Networking::WindowsWebServices::{
    WEBAUTHN_API_VERSION_4, WEBAUTHN_ASSERTION, WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
    WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM, WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_1,
    WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_1, WEBAUTHN_CLIENT_DATA,
    WEBAUTHN_CLIENT_DATA_CURRENT_VERSION, WEBAUTHN_COSE_CREDENTIAL_PARAMETER,
    WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION, WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    WEBAUTHN_CREDENTIAL, WEBAUTHN_CREDENTIAL_ATTESTATION, WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
    WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY, WEBAUTHN_CREDENTIALS, WEBAUTHN_HASH_ALGORITHM_SHA_256,
    WEBAUTHN_RP_ENTITY_INFORMATION, WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
    WEBAUTHN_USER_ENTITY_INFORMATION, WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
    WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED, WebAuthNAuthenticatorGetAssertion,
    WebAuthNAuthenticatorMakeCredential, WebAuthNFreeAssertion, WebAuthNFreeCredentialAttestation,
    WebAuthNGetApiVersionNumber,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{Error, HRESULT, PCWSTR};

use super::text::wide;
use crate::approval::{Assertion, Authenticator};

const ES256: i32 = -7;
const PROMPT_MILLISECONDS: u32 = 60_000;
const USER_ID: [u8; 16] = *b"agent-hub-client";
const NAME: &str = "Agent hub";

#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsHello;

struct Created(*const WEBAUTHN_CREDENTIAL_ATTESTATION);

impl Drop for Created {
    fn drop(&mut self) {
        unsafe { WebAuthNFreeCredentialAttestation(Some(self.0)) };
    }
}

struct Asserted(*const WEBAUTHN_ASSERTION);

impl Drop for Asserted {
    fn drop(&mut self) {
        unsafe { WebAuthNFreeAssertion(self.0) };
    }
}

impl Authenticator for WindowsHello {
    fn create(&self, client_data: &[u8]) -> Result<Vec<u8>, SignerError> {
        supported()?;
        let (party, name, mut user_id) = (wide(WEBAUTHN_RP_ID), wide(NAME), USER_ID);
        let party = WEBAUTHN_RP_ENTITY_INFORMATION {
            dwVersion: WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
            pwszId: PCWSTR(party.as_ptr()),
            pwszName: PCWSTR(name.as_ptr()),
            pwszIcon: PCWSTR::null(),
        };
        let user = WEBAUTHN_USER_ENTITY_INFORMATION {
            dwVersion: WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
            cbId: length(&user_id)?,
            pbId: user_id.as_mut_ptr(),
            pwszName: PCWSTR(name.as_ptr()),
            pwszIcon: PCWSTR::null(),
            pwszDisplayName: PCWSTR(name.as_ptr()),
        };
        let mut algorithm = WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: ES256,
        };
        let algorithms = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
            cCredentialParameters: 1,
            pCredentialParameters: &raw mut algorithm,
        };
        let options = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
            dwVersion: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_1,
            dwTimeoutMilliseconds: PROMPT_MILLISECONDS,
            dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
            dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
            dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
            ..Default::default()
        };
        let mut client_data = client_data.to_vec();
        let client_data = described(&mut client_data)?;
        let created = unsafe {
            WebAuthNAuthenticatorMakeCredential(
                GetForegroundWindow(),
                &raw const party,
                &raw const user,
                &raw const algorithms,
                &raw const client_data,
                Some(&raw const options),
            )
        }
        .map_err(|error| refused(&error))?;
        let created = Created(created);
        let attestation = unsafe { &*created.0 };
        Ok(unsafe {
            copied(
                attestation.pbAuthenticatorData,
                attestation.cbAuthenticatorData,
            )
        })
    }

    fn assert(&self, credential_id: &[u8], client_data: &[u8]) -> Result<Assertion, SignerError> {
        supported()?;
        let party = wide(WEBAUTHN_RP_ID);
        let mut id = credential_id.to_vec();
        let mut credential = WEBAUTHN_CREDENTIAL {
            dwVersion: WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
            cbId: length(&id)?,
            pbId: id.as_mut_ptr(),
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
        };
        let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
            dwVersion: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_1,
            dwTimeoutMilliseconds: PROMPT_MILLISECONDS,
            CredentialList: WEBAUTHN_CREDENTIALS {
                cCredentials: 1,
                pCredentials: &raw mut credential,
            },
            dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
            dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
            ..Default::default()
        };
        let mut client_data = client_data.to_vec();
        let client_data = described(&mut client_data)?;
        let asserted = unsafe {
            WebAuthNAuthenticatorGetAssertion(
                GetForegroundWindow(),
                PCWSTR(party.as_ptr()),
                &raw const client_data,
                Some(&raw const options),
            )
        }
        .map_err(|error| refused(&error))?;
        let asserted = Asserted(asserted);
        let assertion = unsafe { &*asserted.0 };
        Ok(unsafe {
            Assertion {
                authenticator_data: copied(
                    assertion.pbAuthenticatorData,
                    assertion.cbAuthenticatorData,
                ),
                signature_der: copied(assertion.pbSignature, assertion.cbSignature),
            }
        })
    }
}

fn supported() -> Result<(), SignerError> {
    let version = unsafe { WebAuthNGetApiVersionNumber() };
    if version < WEBAUTHN_API_VERSION_4 {
        tracing::error!(version, "Windows 11 22H2 or later is needed for ES256");
        return Err(SignerError::Unavailable);
    }
    Ok(())
}

fn described(client_data: &mut [u8]) -> Result<WEBAUTHN_CLIENT_DATA, SignerError> {
    Ok(WEBAUTHN_CLIENT_DATA {
        dwVersion: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: length(client_data)?,
        pbClientDataJSON: client_data.as_mut_ptr(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    })
}

fn length(bytes: &[u8]) -> Result<u32, SignerError> {
    u32::try_from(bytes.len()).map_err(|_| SignerError::Unavailable)
}

unsafe fn copied(bytes: *const u8, length: u32) -> Vec<u8> {
    if bytes.is_null() {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(bytes, length as usize) }.to_vec()
}

fn refused(error: &Error) -> SignerError {
    let code = error.code();
    if code == NTE_USER_CANCELLED || code == HRESULT::from_win32(ERROR_CANCELLED.0) {
        return SignerError::Cancelled;
    }
    tracing::warn!(%error, "Windows Hello did not confirm");
    if code == NTE_NOT_FOUND {
        SignerError::Invalidated
    } else {
        SignerError::Unavailable
    }
}
