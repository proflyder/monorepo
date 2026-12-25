use std::time::Duration;

use data_encoding::BASE64URL_NOPAD;
use home_secret::{Secret, Token};
use reqwest::{Client, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{Access, IssuedToken, PairingCodes, SignIn, SignInError};
use crate::random;
use crate::t3::http::{body, loopback_client, send};
use crate::t3::{Origin, T3Error};

const REDIRECT: &str = "http://127.0.0.1/t3-adapter";
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub struct OAuthSignIn<P> {
    http: Client,
    origin: Origin,
    access: Access,
    pairing: P,
}

#[derive(Deserialize)]
struct Registered {
    client_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Decided {
    redirect_to: String,
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    token_type: String,
    expires_in: u32,
    scope: String,
}

impl<P: PairingCodes> OAuthSignIn<P> {
    pub fn new(origin: Origin, access: Access, pairing: P) -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: loopback_client()?,
            origin,
            access,
            pairing,
        })
    }

    async fn json<T: DeserializeOwned>(&self, path: &str, content: &Value) -> Result<T, T3Error> {
        let request = self
            .http
            .post(self.origin.at(path))
            .timeout(TIMEOUT)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ORIGIN, self.origin.as_str())
            .body(content.to_string());
        decode(&accepted(request).await?)
    }

    async fn form(&self, path: &str, fields: &[(&str, &str)]) -> Result<Vec<u8>, T3Error> {
        accepted(
            self.http
                .post(self.origin.at(path))
                .timeout(TIMEOUT)
                .form(fields),
        )
        .await
    }

    fn code_from(&self, redirect: &str, state: &str) -> Result<Secret, SignInError> {
        let url = Url::parse(redirect).map_err(|_| SignInError::Mismatch)?;
        let expected = Url::parse(REDIRECT).map_err(|_| SignInError::Mismatch)?;
        let field = |name: &str| {
            let mut values = url.query_pairs().filter(|(key, _)| key == name);
            let value = values.next().map(|(_, value)| value.into_owned());
            value.filter(|_| values.next().is_none())
        };
        let same_target = url.origin() == expected.origin() && url.path() == expected.path();
        if !same_target
            || field("state").as_deref() != Some(state)
            || field("iss").as_deref() != Some(self.origin.as_str())
        {
            return Err(SignInError::Mismatch);
        }
        field("code").map(Secret::new).ok_or(SignInError::Mismatch)
    }
}

impl<P: PairingCodes> SignIn for OAuthSignIn<P> {
    async fn sign_in(&self) -> Result<IssuedToken, SignInError> {
        let registered: Registered = self
            .json(
                "/oauth/mcp/register",
                &json!({
                    "client_name": "t3-adapter",
                    "redirect_uris": [REDIRECT],
                    "token_endpoint_auth_method": "none",
                }),
            )
            .await?;
        let verifier = Secret::new(BASE64URL_NOPAD.encode(&random::bytes::<32>()));
        let state = BASE64URL_NOPAD.encode(&random::bytes::<16>());
        let resource = self.origin.at("/mcp");
        let pairing = self.pairing.code().await?;
        let decided: Decided = self
            .json(
                "/oauth/mcp/decision",
                &json!({
                    "authorization": {
                        "response_type": "code",
                        "client_id": registered.client_id,
                        "redirect_uri": REDIRECT,
                        "code_challenge":
                            BASE64URL_NOPAD.encode(&Sha256::digest(verifier.expose())),
                        "code_challenge_method": "S256",
                        "state": state,
                        "resource": resource,
                    },
                    "decision": {
                        "_tag": "pairing-code",
                        "access": self.access.as_str(),
                        "code": pairing.expose(),
                    },
                }),
            )
            .await?;
        let code = self.code_from(&decided.redirect_to, &state)?;
        let answer = self
            .form(
                "/oauth/mcp/token",
                &[
                    ("grant_type", "authorization_code"),
                    ("code", code.expose()),
                    ("redirect_uri", REDIRECT),
                    ("client_id", &registered.client_id),
                    ("code_verifier", verifier.expose()),
                    ("resource", &resource),
                ],
            )
            .await?;
        let granted: Granted = decode(&answer)?;
        let token = Token::new(granted.access_token);
        let mut scopes: Vec<_> = granted.scope.split(' ').collect();
        scopes.sort_unstable();
        let mut expected = self.access.scopes().to_vec();
        expected.sort_unstable();
        if granted.token_type != "Bearer" || scopes != expected || token.expose().is_empty() {
            self.revoke(&token).await?;
            return Err(SignInError::Mismatch);
        }
        Ok(IssuedToken {
            token,
            lifetime_s: granted.expires_in,
        })
    }

    async fn revoke(&self, token: &Token) -> Result<(), SignInError> {
        self.form("/oauth/mcp/revoke", &[("token", token.expose())])
            .await?;
        Ok(())
    }
}

async fn accepted(request: reqwest::RequestBuilder) -> Result<Vec<u8>, T3Error> {
    let response = send(request).await?;
    if !response.status().is_success() {
        return Err(T3Error::Refused);
    }
    body(response, MAX_BODY_BYTES).await
}

fn decode<T: DeserializeOwned>(content: &[u8]) -> Result<T, T3Error> {
    serde_json::from_slice(content).map_err(|_| T3Error::Unexpected)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoCodes;

    impl PairingCodes for NoCodes {
        async fn code(&self) -> Result<Secret, SignInError> {
            Err(SignInError::Pairing)
        }
    }

    #[test]
    fn a_code_counts_only_with_the_own_state_issuer_and_target() {
        let origin: Origin = "http://127.0.0.1:3773".parse().expect("origin");
        let sign_in = OAuthSignIn::new(origin, Access::ReadOnly, NoCodes).expect("client");
        let code = |redirect: &str| {
            sign_in
                .code_from(redirect, "s")
                .map(|c| c.expose().to_owned())
        };
        let issuer = "iss=http%3A%2F%2F127.0.0.1%3A3773";
        assert_eq!(
            code(&format!("{REDIRECT}?code=c&state=s&{issuer}")),
            Ok("c".to_owned())
        );
        for redirect in [
            format!("{REDIRECT}?code=c&state=other&{issuer}"),
            format!("{REDIRECT}?code=c&state=s"),
            format!("{REDIRECT}?state=s&{issuer}"),
            format!("{REDIRECT}?code=c&code=d&state=s&{issuer}"),
            format!("{REDIRECT}?error=access_denied&state=s&{issuer}"),
            format!("http://192.0.2.1/t3-adapter?code=c&state=s&{issuer}"),
            "nonsense".to_owned(),
        ] {
            assert_eq!(code(&redirect), Err(SignInError::Mismatch), "{redirect}");
        }
    }
}
