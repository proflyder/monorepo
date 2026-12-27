use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, bail, ensure};
use node_release::system::replace_file;
use serde::{Deserialize, Serialize};

use crate::keys::PublicKey;

const ACCOUNT: &str = "t3-backup";
const PORT: u16 = 22;
const HOST_KEY: &str = "ssh-ed25519";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub account: String,
    pub host: String,
    pub port: u16,
    pub host_key: String,
}

impl Server {
    pub fn new(address: &str, host_key: &str) -> anyhow::Result<Self> {
        let (account, rest) = address.split_once('@').unwrap_or((ACCOUNT, address));
        let (host, port) = match rest.split_once(':') {
            Some((host, port)) => (host, port.parse().context("the port is not a number")?),
            None => (rest, PORT),
        };
        for part in [account, host] {
            let plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_".contains(&byte);
            ensure!(
                !part.is_empty() && !part.starts_with('-') && part.bytes().all(plain),
                "the address looks like 192.0.2.27 or host.example.com:22"
            );
        }
        let mut words = host_key.split_whitespace();
        let (Some(HOST_KEY), Some(body)) = (words.next(), words.next()) else {
            bail!("the host key looks like `{HOST_KEY} AAAA…`");
        };
        let is_key = |byte: u8| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte);
        ensure!(body.bytes().all(is_key), "the host key is damaged");
        Ok(Self {
            account: account.to_owned(),
            host: host.to_owned(),
            port,
            host_key: format!("{HOST_KEY} {body}"),
        })
    }
}

impl fmt::Display for Server {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}@{}:{}", self.account, self.host, self.port)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub public_key: String,
    pub server: Option<Server>,
    pub projects: Vec<PathBuf>,
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(text) => {
                let config: Self = serde_json::from_slice(&text)
                    .with_context(|| format!("{} is damaged", path.display()))?;
                config.public_key()?;
                Ok(Some(config))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("cannot read the settings of the copies"),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(self)? + "\n";
        replace_file(path, text.as_bytes(), 0o600, |_| Ok(()))
            .context("cannot write the settings of the copies")
    }

    pub fn public_key(&self) -> anyhow::Result<PublicKey> {
        PublicKey::from_str(&self.public_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_cannot_become_an_option_of_ssh() {
        let server = Server::new("192.0.2.27", "ssh-ed25519 AAAA= root@host").expect("server");
        assert_eq!(server.to_string(), "t3-backup@192.0.2.27:22");
        assert_eq!(server.host_key, "ssh-ed25519 AAAA=");
        let server = Server::new("me@host.example.com:2222", "ssh-ed25519 AAAA").expect("server");
        assert_eq!(server.to_string(), "me@host.example.com:2222");
        for address in [
            "",
            "-oProxyCommand=x",
            "a b",
            "host:x",
            "-l@host",
            "host\nx",
        ] {
            assert!(
                Server::new(address, "ssh-ed25519 AAAA").is_err(),
                "{address}"
            );
        }
        for key in ["", "ssh-ed25519", "ssh-rsa AAAA", "ssh-ed25519 AA\"A"] {
            assert!(Server::new("host", key).is_err(), "{key}");
        }
    }
}
