mod file;
mod live;

pub use file::{ConfigFile, ConfigSource};
pub use live::LiveConfig;

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use hub_identity::attestation::AndroidApp;
use hub_identity::file::FileError;
use hub_policy::rules::{AppLimits, LimitOutOfRange, Rules};
use hub_protocol::contract::{MAX_NAME_BYTES, MAX_RELAY_ADDRESS_CHARS};
use hub_protocol::key::{AppId, KeyDigest, KeyError};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::platform::Caller;

const MAX_APPS: usize = 32;
const MAX_PACKAGE_BYTES: usize = 255;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("the configuration is not valid YAML of the expected form: {0}")]
    Form(String),
    #[error("{0}")]
    AppId(#[from] KeyError),
    #[error("{0}")]
    Limit(#[from] LimitOutOfRange),
    #[error("node_name is not 1 to 64 bytes of printable text")]
    NodeName,
    #[error("relay_address is not an IP address with a port")]
    RelayAddress,
    #[error("relay_key is not the SHA-256 of a key in hexadecimal form")]
    RelayKey,
    #[error("android_app is not a package name and a SHA-256 in hexadecimal form")]
    AndroidApp,
    #[error("client_relay_address is not 1 to 255 printable ASCII characters")]
    ClientRelayAddress,
    #[error("more than {MAX_APPS} applications")]
    TooManyApps,
    #[error("{0}: connect is not tcp:<loopback address>:<port> or unix:<absolute path>")]
    Endpoint(AppId),
    #[error("{0}: owner and viewer need connect, assistant needs adapter")]
    Access(AppId),
    #[error("{0}: a second application for the assistant role")]
    SecondAssistantApp(AppId),
    #[error("{0}: an adapter needs a mode, and tasks go with the assistant role")]
    AdapterModes(AppId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

impl Endpoint {
    fn parse(text: &str) -> Option<Self> {
        if let Some(address) = text.strip_prefix("tcp:") {
            let address: SocketAddr = address.parse().ok()?;
            return (address.ip().is_loopback() && address.port() != 0)
                .then_some(Self::Tcp(address));
        }
        let path = PathBuf::from(text.strip_prefix("unix:")?);
        path.is_absolute().then_some(Self::Unix(path))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterMode {
    Signals,
    Tasks,
}

impl AdapterMode {
    #[must_use]
    pub fn socket_name(self, app: &AppId) -> String {
        let mode = match self {
            Self::Signals => "signals",
            Self::Tasks => "tasks",
        };
        format!("{app}.{mode}.sock")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterConfig {
    #[cfg(unix)]
    pub uid: u32,
    #[cfg(unix)]
    pub gid: u32,
    pub modes: BTreeSet<AdapterMode>,
}

impl AdapterConfig {
    #[must_use]
    pub const fn caller(&self) -> Caller {
        #[cfg(unix)]
        return Caller {
            user: self.uid,
            group: self.gid,
        };
        #[cfg(windows)]
        Caller
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppConfig {
    pub endpoint: Option<Endpoint>,
    pub adapter: Option<AdapterConfig>,
    pub limits: AppLimits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayConfig {
    pub address: SocketAddr,
    pub key: KeyDigest,
}

impl RelayConfig {
    fn parse(address: &str, key: &str) -> Result<Self, ConfigError> {
        let address: SocketAddr = address.parse().map_err(|_| ConfigError::RelayAddress)?;
        if address.port() == 0 {
            return Err(ConfigError::RelayAddress);
        }
        let digest = hex::decode(key).map_err(|_| ConfigError::RelayKey)?;
        let key = KeyDigest::try_from(&digest[..]).map_err(|_| ConfigError::RelayKey)?;
        Ok(Self { address, key })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeConfig {
    pub node_name: String,
    pub relay: RelayConfig,
    pub client_relay_address: String,
    pub android_app: Option<AndroidApp>,
    pub apps: BTreeMap<AppId, AppConfig>,
    pub rules: Rules,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    node_name: String,
    relay_address: String,
    relay_key: String,
    client_relay_address: String,
    android_app: Option<RawAndroidApp>,
    #[serde(default)]
    apps: BTreeMap<String, RawApp>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAndroidApp {
    package: String,
    signing_certificate_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawApp {
    connect: Option<String>,
    adapter: Option<AdapterConfig>,
    #[serde(default)]
    max_duration_s: RawLimits,
    assistant: Option<RawTerm>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLimits {
    owner: Option<u64>,
    viewer: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawTerm {
    UntilRevoked,
}

#[must_use]
pub fn is_display_name(text: &str) -> bool {
    (1..=MAX_NAME_BYTES).contains(&text.len())
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

impl NodeConfig {
    pub fn parse(content: &[u8]) -> Result<Self, ConfigError> {
        let text =
            std::str::from_utf8(content).map_err(|error| ConfigError::Form(error.to_string()))?;
        let raw: RawConfig =
            serde_saphyr::from_str(text).map_err(|error| ConfigError::Form(error.to_string()))?;
        if !is_display_name(&raw.node_name) {
            return Err(ConfigError::NodeName);
        }
        let relay = RelayConfig::parse(&raw.relay_address, &raw.relay_key)?;
        let printable = raw
            .client_relay_address
            .bytes()
            .all(|byte| byte.is_ascii_graphic());
        if !printable || !(1..=MAX_RELAY_ADDRESS_CHARS).contains(&raw.client_relay_address.len()) {
            return Err(ConfigError::ClientRelayAddress);
        }
        let android_app = raw.android_app.map(parse_android_app).transpose()?;
        if raw.apps.len() > MAX_APPS {
            return Err(ConfigError::TooManyApps);
        }
        let apps = raw
            .apps
            .into_iter()
            .map(|(id, app)| {
                let id = AppId::parse(&id)?;
                parse_app(&id, app).map(|app| (id, app))
            })
            .collect::<Result<BTreeMap<_, _>, ConfigError>>()?;
        check_assistant(&apps)?;
        let limits = apps
            .iter()
            .map(|(id, app)| (id.clone(), app.limits))
            .collect();
        Ok(Self {
            node_name: raw.node_name,
            relay,
            client_relay_address: raw.client_relay_address,
            android_app,
            rules: Rules::new(content_revision(content), limits)?,
            apps,
        })
    }
}

fn parse_android_app(raw: RawAndroidApp) -> Result<AndroidApp, ConfigError> {
    let package = raw.package;
    let named = (1..=MAX_PACKAGE_BYTES).contains(&package.len())
        && package
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(is_package_byte));
    let signing_certificate = hex::decode(raw.signing_certificate_sha256)
        .ok()
        .and_then(|digest| digest.try_into().ok())
        .filter(|_| named && package.contains('.'))
        .ok_or(ConfigError::AndroidApp)?;
    Ok(AndroidApp {
        package,
        signing_certificate,
    })
}

const fn is_package_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn parse_app(id: &AppId, raw: RawApp) -> Result<AppConfig, ConfigError> {
    let endpoint = raw
        .connect
        .map(|text| Endpoint::parse(&text).ok_or_else(|| ConfigError::Endpoint(id.clone())))
        .transpose()?;
    let limits = AppLimits {
        owner: raw.max_duration_s.owner.map(Duration::from_secs),
        viewer: raw.max_duration_s.viewer.map(Duration::from_secs),
        assistant_until_revoked: matches!(raw.assistant, Some(RawTerm::UntilRevoked)),
    };
    let opened = limits.owner.is_some() || limits.viewer.is_some();
    if (opened && endpoint.is_none()) || (limits.assistant_until_revoked && raw.adapter.is_none()) {
        return Err(ConfigError::Access(id.clone()));
    }
    if let Some(AdapterConfig { modes, .. }) = &raw.adapter
        && (modes.is_empty()
            || modes.contains(&AdapterMode::Tasks) != limits.assistant_until_revoked)
    {
        return Err(ConfigError::AdapterModes(id.clone()));
    }
    Ok(AppConfig {
        endpoint,
        adapter: raw.adapter,
        limits,
    })
}

fn check_assistant(apps: &BTreeMap<AppId, AppConfig>) -> Result<(), ConfigError> {
    let mut assistant = false;
    for (id, app) in apps {
        if app.limits.assistant_until_revoked && std::mem::replace(&mut assistant, true) {
            return Err(ConfigError::SecondAssistantApp(id.clone()));
        }
    }
    Ok(())
}

fn content_revision(content: &[u8]) -> u64 {
    let digest = Sha256::digest(content);
    let (head, _) = digest.split_first_chunk().expect("a digest has 32 bytes");
    u64::from_be_bytes(*head)
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests;
