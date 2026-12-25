use std::fmt;

use data_encoding::BASE64URL_NOPAD;
use hub_protocol::contract::JOIN_TOKEN_BYTES;
use zeroize::{Zeroize as _, ZeroizeOnDrop, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a join token")]
pub struct JoinTokenError;

#[derive(Clone, PartialEq, Eq, ZeroizeOnDrop)]
pub struct JoinToken([u8; JOIN_TOKEN_BYTES]);

impl JoinToken {
    #[must_use]
    pub fn generate() -> Self {
        Self(rand::random())
    }

    pub fn parse(text: &str) -> Result<Self, JoinTokenError> {
        let mut bytes = BASE64URL_NOPAD
            .decode(text.trim().as_bytes())
            .map_err(|_| JoinTokenError)?;
        let token = <[u8; JOIN_TOKEN_BYTES]>::try_from(bytes.as_slice()).map(Self);
        bytes.zeroize();
        token.map_err(|_| JoinTokenError)
    }

    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64URL_NOPAD.encode(&self.0))
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; JOIN_TOKEN_BYTES] {
        &self.0
    }
}

impl fmt::Debug for JoinToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JoinToken(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_survives_its_text_form_and_hides_in_debug_output() {
        let token = JoinToken::generate();
        let text = token.to_text();
        assert_eq!(JoinToken::parse(&format!("{}\n", *text)), Ok(token.clone()));
        assert!(!format!("{token:?}").contains(&*text));
        for damaged in ["", "AA", &text[1..], &format!("{}A", *text), "!"] {
            assert_eq!(JoinToken::parse(damaged), Err(JoinTokenError));
        }
    }
}
