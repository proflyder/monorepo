use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use data_encoding::BASE64;
use hub_identity::approval::ApprovalKey;
use hub_identity::file::{FileError, read_private, replace_private};
use hub_protocol::channel::Role;
use hub_protocol::contract::MAX_LIST_ENTRIES;
use hub_protocol::key::{AppId, ClientId, PublicKey};
use serde::{Deserialize, Serialize};

use crate::config::is_display_name;
use crate::{from_unix_ms, lock, unix_ms};

const MAX_REGISTRY_BYTES: u64 = 1024 * 1024;
const FORMAT: u32 = 1;
const LAST_SEEN_PRECISION: Duration = Duration::from_secs(3600);

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("the client list is damaged")]
    Damaged,
    #[error("the node has the maximum number of clients")]
    Full,
    #[error("the client or one of its keys is already enrolled")]
    Duplicate,
    #[error("the client is not enrolled")]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub name: String,
    pub role: Role,
    pub channel: PublicKey,
    pub approval: Option<ApprovalKey>,
    pub apps: BTreeSet<AppId>,
    pub enrolled_at: SystemTime,
    pub last_seen: SystemTime,
}

impl Client {
    #[must_use]
    pub fn id(&self) -> ClientId {
        ClientId::from(self.channel.digest())
    }

    fn holds(&self, key: &PublicKey) -> bool {
        self.channel == *key
            || self
                .approval
                .as_ref()
                .is_some_and(|approval| approval.public_key() == key)
    }
}

#[derive(Debug)]
struct State {
    clients: Vec<Client>,
    stored: bool,
}

#[derive(Debug)]
pub struct ClientRegistry {
    path: PathBuf,
    state: Mutex<State>,
}

impl ClientRegistry {
    pub fn load(path: PathBuf) -> Result<Self, RegistryError> {
        let clients = match read_private(&path, MAX_REGISTRY_BYTES) {
            Ok(content) => decode(&content)?,
            Err(FileError::Missing(_)) => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            path,
            state: Mutex::new(State {
                clients,
                stored: true,
            }),
        })
    }

    #[must_use]
    pub fn by_key(&self, channel: &PublicKey) -> Option<Client> {
        self.find(|client| client.channel == *channel)
    }

    #[must_use]
    pub fn get(&self, id: &ClientId) -> Option<Client> {
        self.find(|client| client.id() == *id)
    }

    #[must_use]
    pub fn list(&self) -> Vec<Client> {
        lock(&self.state).clients.clone()
    }

    pub fn check_new(&self, keys: &[&PublicKey]) -> Result<(), RegistryError> {
        if lock(&self.state).clients.len() >= MAX_LIST_ENTRIES {
            return Err(RegistryError::Full);
        }
        self.check_unused(keys)
    }

    pub fn check_unused(&self, keys: &[&PublicKey]) -> Result<(), RegistryError> {
        check_unused(&lock(&self.state).clients, keys)
    }

    pub fn add(&self, client: &Client) -> Result<(), RegistryError> {
        let approval = client.approval.as_ref().map(ApprovalKey::public_key);
        let keys: Vec<&PublicKey> = std::iter::once(&client.channel).chain(approval).collect();
        self.check_new(&keys)?;
        self.change(|clients| {
            clients.push(client.clone());
            Ok(())
        })
    }

    pub fn replace_approval(&self, id: &ClientId, key: ApprovalKey) -> Result<(), RegistryError> {
        self.change(|clients| {
            check_unused(clients, &[key.public_key()])?;
            let client = clients
                .iter_mut()
                .find(|client| client.id() == *id)
                .ok_or(RegistryError::Unknown)?;
            client.approval = Some(key);
            Ok(())
        })
    }

    pub fn remove(&self, id: &ClientId) -> Result<(), RegistryError> {
        let mut state = lock(&self.state);
        let before = state.clients.len();
        state.clients.retain(|client| client.id() != *id);
        if state.clients.len() == before {
            return Err(RegistryError::Unknown);
        }
        state.stored = false;
        let stored = self.store(&mut state);
        drop(state);
        stored
    }

    pub fn seen(&self, id: &ClientId, now: SystemTime) {
        let mut state = lock(&self.state);
        if let Some(client) = state.clients.iter_mut().find(|client| client.id() == *id) {
            let stale = now
                .duration_since(client.last_seen)
                .is_ok_and(|elapsed| elapsed >= LAST_SEEN_PRECISION);
            client.last_seen = now;
            state.stored &= !stale;
        }
    }

    pub fn store_pending(&self) -> Result<(), RegistryError> {
        let mut state = lock(&self.state);
        let stored = if state.stored {
            Ok(())
        } else {
            self.store(&mut state)
        };
        drop(state);
        stored
    }

    fn find(&self, matches: impl Fn(&Client) -> bool) -> Option<Client> {
        lock(&self.state)
            .clients
            .iter()
            .find(|client| matches(client))
            .cloned()
    }

    fn change(
        &self,
        change: impl FnOnce(&mut Vec<Client>) -> Result<(), RegistryError>,
    ) -> Result<(), RegistryError> {
        let mut state = lock(&self.state);
        let mut clients = state.clients.clone();
        change(&mut clients)?;
        replace_private(&self.path, &encode(&clients))?;
        *state = State {
            clients,
            stored: true,
        };
        drop(state);
        Ok(())
    }

    fn store(&self, state: &mut State) -> Result<(), RegistryError> {
        replace_private(&self.path, &encode(&state.clients))?;
        state.stored = true;
        Ok(())
    }
}

fn check_unused(clients: &[Client], keys: &[&PublicKey]) -> Result<(), RegistryError> {
    let used = keys
        .iter()
        .any(|key| clients.iter().any(|client| client.holds(key)));
    if used {
        Err(RegistryError::Duplicate)
    } else {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRegistry {
    format: u32,
    clients: Vec<StoredClient>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredClient {
    name: String,
    role: StoredRole,
    channel_key: String,
    approval_key: Option<StoredApproval>,
    apps: Vec<String>,
    enrolled_at_unix_ms: i64,
    last_seen_unix_ms: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredRole {
    Owner,
    Viewer,
    Assistant,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredApproval {
    Ecdsa(String),
    Webauthn(String),
}

fn encode(clients: &[Client]) -> Vec<u8> {
    let stored = StoredRegistry {
        format: FORMAT,
        clients: clients.iter().map(StoredClient::from).collect(),
    };
    serde_json::to_vec_pretty(&stored).expect("a client list is valid JSON")
}

fn decode(content: &[u8]) -> Result<Vec<Client>, RegistryError> {
    let stored: StoredRegistry =
        serde_json::from_slice(content).map_err(|_| RegistryError::Damaged)?;
    if stored.format != FORMAT || stored.clients.len() > MAX_LIST_ENTRIES {
        return Err(RegistryError::Damaged);
    }
    let mut clients = Vec::with_capacity(stored.clients.len());
    for client in stored.clients {
        let client = Client::try_from(client)?;
        let approval = client.approval.as_ref().map(ApprovalKey::public_key);
        let keys: Vec<&PublicKey> = std::iter::once(&client.channel).chain(approval).collect();
        check_unused(&clients, &keys).map_err(|_| RegistryError::Damaged)?;
        clients.push(client);
    }
    Ok(clients)
}

impl From<&Client> for StoredClient {
    fn from(client: &Client) -> Self {
        let text = |key: &PublicKey| BASE64.encode(key.spki());
        Self {
            name: client.name.clone(),
            role: match client.role {
                Role::ROLE_OWNER => StoredRole::Owner,
                Role::ROLE_VIEWER => StoredRole::Viewer,
                Role::ROLE_ASSISTANT | Role::ROLE_UNSPECIFIED => StoredRole::Assistant,
            },
            channel_key: text(&client.channel),
            approval_key: client.approval.as_ref().map(|approval| match approval {
                ApprovalKey::Ecdsa(key) => StoredApproval::Ecdsa(text(key)),
                ApprovalKey::WebAuthn(key) => StoredApproval::Webauthn(text(key)),
            }),
            apps: client.apps.iter().map(AppId::to_string).collect(),
            enrolled_at_unix_ms: unix_ms(client.enrolled_at),
            last_seen_unix_ms: unix_ms(client.last_seen),
        }
    }
}

impl TryFrom<StoredClient> for Client {
    type Error = RegistryError;

    fn try_from(stored: StoredClient) -> Result<Self, RegistryError> {
        if !is_display_name(&stored.name) {
            return Err(RegistryError::Damaged);
        }
        Ok(Self {
            name: stored.name,
            role: match stored.role {
                StoredRole::Owner => Role::ROLE_OWNER,
                StoredRole::Viewer => Role::ROLE_VIEWER,
                StoredRole::Assistant => Role::ROLE_ASSISTANT,
            },
            channel: public_key(&stored.channel_key)?,
            approval: stored
                .approval_key
                .map(|approval| match approval {
                    StoredApproval::Ecdsa(key) => public_key(&key).map(ApprovalKey::Ecdsa),
                    StoredApproval::Webauthn(key) => public_key(&key).map(ApprovalKey::WebAuthn),
                })
                .transpose()?,
            apps: stored
                .apps
                .iter()
                .map(|app| AppId::parse(app).map_err(|_| RegistryError::Damaged))
                .collect::<Result<_, _>>()?,
            enrolled_at: from_unix_ms(stored.enrolled_at_unix_ms),
            last_seen: from_unix_ms(stored.last_seen_unix_ms),
        })
    }
}

fn public_key(text: &str) -> Result<PublicKey, RegistryError> {
    let spki = BASE64
        .decode(text.as_bytes())
        .map_err(|_| RegistryError::Damaged)?;
    PublicKey::from_spki(&spki).map_err(|_| RegistryError::Damaged)
}

#[cfg(all(test, unix))]
mod tests;
