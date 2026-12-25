use std::path::Path;

use anyhow::{Context, ensure};
use serde::Deserialize;

use crate::repository::Repository;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub app_id: u64,
    pub installation_id: u64,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub repositories: Vec<Repository>,
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn parse(text: &[u8]) -> anyhow::Result<Self> {
        let config: Self = serde_json::from_slice(text)?;
        ensure!(
            config.app_id > 0 && config.installation_id > 0,
            "the GitHub App is not configured"
        );
        for (index, account) in config.accounts.iter().enumerate() {
            ensure!(account.uid > 0, "root cannot be an account");
            ensure!(
                config.accounts[..index]
                    .iter()
                    .all(|other| other.uid != account.uid),
                "two accounts share a user"
            );
        }
        Ok(config)
    }

    #[must_use]
    pub fn account(&self, uid: u32) -> Option<&Account> {
        self.accounts.iter().find(|account| account.uid == uid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_is_found_by_its_user() {
        let config = Config::parse(
            br#"{"app_id":1,"installation_id":2,"accounts":[{"name":"owner","uid":990,"repositories":["o/r"]}]}"#,
        )
        .expect("config");
        assert_eq!(config.account(990).expect("account").name, "owner");
        assert!(config.account(0).is_none());
        assert!(config.account(991).is_none());
    }

    #[test]
    fn unsafe_or_partial_configuration_is_refused() {
        for text in [
            "{}",
            r#"{"app_id":0,"installation_id":2,"accounts":[]}"#,
            r#"{"app_id":1,"installation_id":2,"accounts":[],"extra":1}"#,
            r#"{"app_id":1,"installation_id":2,"accounts":[{"name":"a","uid":0,"repositories":[]}]}"#,
            r#"{"app_id":1,"installation_id":2,"accounts":[{"name":"a","uid":5,"repositories":["*"]}]}"#,
            r#"{"app_id":1,"installation_id":2,"accounts":[{"name":"a","uid":5,"repositories":[]},{"name":"b","uid":5,"repositories":[]}]}"#,
        ] {
            assert!(Config::parse(text.as_bytes()).is_err(), "{text}");
        }
    }
}
