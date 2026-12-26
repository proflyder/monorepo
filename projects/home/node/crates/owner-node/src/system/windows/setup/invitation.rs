use anyhow::{Context, ensure};
use data_encoding::BASE64URL_NOPAD;
use serde::Deserialize;

use crate::config::NodeConfig;
use crate::draft::Relay;

const PREFIX: &str = "hub-invitation-1.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invitation {
    pub relay: Relay,
    pub token: String,
}

impl Invitation {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let body = text
            .trim()
            .strip_prefix(PREFIX)
            .context("this is not an invitation of the hub")?;
        let decoded = BASE64URL_NOPAD.decode(body.as_bytes()).ok();
        decoded
            .and_then(|text| serde_json::from_slice(&text).ok())
            .context("the invitation is damaged: copy the whole line")
    }

    pub fn is_for(&self, config: &NodeConfig) -> anyhow::Result<()> {
        ensure!(
            self.relay.relay_key == config.relay_key
                && self.relay.relay_address == config.relay_address,
            "the invitation is for another relay than node.json"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::tests::example;

    fn text(value: &serde_json::Value) -> String {
        format!(
            "{PREFIX}{}",
            BASE64URL_NOPAD.encode(value.to_string().as_bytes())
        )
    }

    fn invitation() -> serde_json::Value {
        json!({
            "relay": {
                "relay_address": "192.0.2.10:7443",
                "relay_key": "ab".repeat(32),
                "client_relay_address": "relay.example.com:7444",
            },
            "token": "secret-token",
        })
    }

    #[test]
    fn an_invitation_belongs_to_one_relay() {
        let parsed = Invitation::parse(&format!(" {}\r\n", text(&invitation())));
        let parsed = parsed.expect("invitation");
        assert_eq!(parsed.token, "secret-token");
        parsed.is_for(&example()).expect("this relay");
        let mut config = example();
        config.relay_key = "00".repeat(32);
        assert!(parsed.is_for(&config).is_err());
    }

    #[test]
    fn a_damaged_invitation_is_refused_without_its_content() {
        let whole = text(&invitation());
        let mut extra = invitation();
        extra["other"] = 1.into();
        for damaged in ["", "secret-token", &whole[..whole.len() - 4], &text(&extra)] {
            let error = Invitation::parse(damaged).err().expect("refused");
            assert!(!format!("{error:#}").contains("secret"), "{error:#}");
        }
    }
}
