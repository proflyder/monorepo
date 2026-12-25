use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use rustls_pki_types::PrivateKeyDer;
use rustls_pki_types::pem::PemObject;
use serde_json::json;

use home_secret::Secret;

const CLOCK_TOLERANCE: i64 = 60;
const LIFETIME: i64 = 9 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the app key is not an RSA key in PEM form")]
    Format,
    #[error("the app key cannot sign")]
    Sign,
}

pub struct AppKey {
    app_id: u64,
    pair: RsaKeyPair,
}

impl AppKey {
    pub fn from_pem(app_id: u64, pem: &[u8]) -> Result<Self, KeyError> {
        let key = PrivateKeyDer::from_pem_slice(pem).map_err(|_| KeyError::Format)?;
        let pair = match &key {
            PrivateKeyDer::Pkcs1(der) => RsaKeyPair::from_der(der.secret_pkcs1_der()),
            PrivateKeyDer::Pkcs8(der) => RsaKeyPair::from_pkcs8(der.secret_pkcs8_der()),
            _ => return Err(KeyError::Format),
        }
        .map_err(|_| KeyError::Format)?;
        Ok(Self { app_id, pair })
    }

    pub fn assertion(&self, now: i64) -> Result<Secret, KeyError> {
        let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let header = encode(json!({"alg": "RS256", "typ": "JWT"}));
        let claims = encode(json!({
            "iss": self.app_id.to_string(),
            "iat": now - CLOCK_TOLERANCE,
            "exp": now + LIFETIME,
        }));
        let input = format!("{header}.{claims}");
        let mut signature = vec![0_u8; self.pair.public().modulus_len()];
        self.pair
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                input.as_bytes(),
                &mut signature,
            )
            .map_err(|_| KeyError::Sign)?;
        Ok(Secret::new(format!(
            "{input}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        )))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::LazyLock;

    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    use rsa::RsaPrivateKey;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::{EncodePrivateKey, LineEnding};

    use super::*;

    static KEY: LazyLock<RsaPrivateKey> =
        LazyLock::new(|| RsaPrivateKey::new(&mut rand::rng(), 2048).expect("generate"));

    pub fn pkcs1() -> Vec<u8> {
        KEY.to_pkcs1_pem(LineEnding::LF)
            .expect("encode")
            .as_bytes()
            .to_vec()
    }

    #[test]
    fn the_assertion_is_signed_and_short_lived() {
        let key = AppKey::from_pem(42, &pkcs1()).expect("key");
        let assertion = key.assertion(1_000_000).expect("assertion");
        let (input, signature) = assertion.expose().rsplit_once('.').expect("parts");
        let signature = URL_SAFE_NO_PAD.decode(signature).expect("signature");
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.pair.public().as_ref())
            .verify(input.as_bytes(), &signature)
            .expect("valid signature");
        let claims = URL_SAFE_NO_PAD
            .decode(input.split('.').nth(1).expect("claims"))
            .expect("base64");
        let claims: serde_json::Value = serde_json::from_slice(&claims).expect("json");
        assert_eq!(claims["iss"], "42");
        assert_eq!(claims["iat"], 999_940);
        assert_eq!(claims["exp"], 1_000_540);
    }

    #[test]
    fn both_pem_forms_are_accepted() {
        let pkcs8 = KEY.to_pkcs8_pem(LineEnding::LF).expect("encode");
        assert!(AppKey::from_pem(1, pkcs8.as_bytes()).is_ok());
        assert!(AppKey::from_pem(1, &pkcs1()).is_ok());
    }

    #[test]
    fn other_input_is_not_a_key() {
        for pem in [&b""[..], b"not a key"] {
            assert_eq!(AppKey::from_pem(1, pem).err(), Some(KeyError::Format));
        }
    }
}
