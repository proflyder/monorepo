use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use buffa::Message as _;
use data_encoding::BASE64;
use hub_identity::approval;
use hub_identity::file::{FileError, read_private, remove, replace_private};
use hub_policy::{End, Grant, GrantKey, Policy as _, Term};
use hub_protocol::channel::{GrantAction, Role, SignedEnvelope};
use hub_protocol::contract::MAX_LIST_ENTRIES;
use hub_protocol::key::NodeId;
use hub_protocol::statement::GrantTerms;
use serde::{Deserialize, Serialize};

use super::ClientRegistry;
use crate::config::LiveConfig;
use crate::{from_unix_ms, lock, unix_ms};

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const FORMAT: u32 = 1;

#[derive(Clone, Debug)]
struct Entry {
    key: GrantKey,
    opened_at: SystemTime,
    approval: SignedEnvelope,
}

#[derive(Debug)]
struct State {
    entries: Vec<Entry>,
    stored: bool,
}

#[derive(Debug)]
pub struct StandingGrants {
    path: PathBuf,
    state: Mutex<State>,
}

#[derive(Clone, Copy)]
pub struct Judge<'a> {
    pub node: &'a NodeId,
    pub clients: &'a ClientRegistry,
    pub config: &'a LiveConfig,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFile {
    format: u32,
    grants: Vec<StoredGrant>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredGrant {
    opened_at_unix_ms: i64,
    approval: String,
}

impl StandingGrants {
    #[must_use]
    pub fn load(path: PathBuf, judge: Judge<'_>) -> (Self, Vec<Grant>) {
        let (stored, complete) = match read_private(&path, MAX_FILE_BYTES) {
            Ok(content) => decode(&content).map_or_else(
                || {
                    tracing::error!("the stored grants are damaged, none of them is open");
                    (Vec::new(), false)
                },
                |grants| (grants, true),
            ),
            Err(FileError::Missing(_)) => (Vec::new(), true),
            Err(error) => {
                tracing::error!(%error, "the stored grants cannot be read, none of them is open");
                (Vec::new(), false)
            }
        };
        let found = stored.len();
        let mut entries: Vec<Entry> = Vec::new();
        let mut grants = Vec::new();
        for stored in stored {
            let Some((entry, grant)) = judge.accept(&stored) else {
                tracing::warn!("a stored grant no longer holds and is dropped");
                continue;
            };
            if entries.iter().all(|other| other.key != entry.key) {
                entries.push(entry);
                grants.push(grant);
            }
        }
        let state = State {
            stored: complete && entries.len() == found,
            entries,
        };
        let state = Mutex::new(state);
        (Self { path, state }, grants)
    }

    pub fn add(&self, grant: &Grant, approval: SignedEnvelope) -> Result<(), FileError> {
        let mut state = lock(&self.state);
        let mut entries = state.entries.clone();
        entries.retain(|entry| entry.key != grant.key);
        entries.push(Entry {
            key: grant.key.clone(),
            opened_at: grant.opened_at,
            approval,
        });
        replace_private(&self.path, &encode(&entries))?;
        *state = State {
            entries,
            stored: true,
        };
        drop(state);
        Ok(())
    }

    pub fn forget(&self, closed: &[GrantKey]) -> Result<(), FileError> {
        let mut state = lock(&self.state);
        let before = state.entries.len();
        state.entries.retain(|entry| !closed.contains(&entry.key));
        state.stored &= state.entries.len() == before;
        drop(state);
        self.store_pending()
    }

    pub fn store_pending(&self) -> Result<(), FileError> {
        let mut state = lock(&self.state);
        if state.stored {
            return Ok(());
        }
        let stored = if state.entries.is_empty() {
            remove(&self.path)
        } else {
            replace_private(&self.path, &encode(&state.entries))
        };
        state.stored = stored.is_ok();
        drop(state);
        if stored.is_err() {
            let _ = remove(&self.path);
        }
        stored
    }
}

impl Judge<'_> {
    fn accept(&self, stored: &StoredGrant) -> Option<(Entry, Grant)> {
        let bytes = BASE64.decode(stored.approval.as_bytes()).ok()?;
        let envelope = SignedEnvelope::decode_from_slice(&bytes).ok()?;
        let approver = GrantTerms::decode(&envelope.payload).ok()?.client;
        let approver = self.clients.get(&approver)?;
        let key = approver.approval.as_ref()?;
        let terms = approval::verify(&envelope, &envelope.payload, key).ok()?;
        let target = self.clients.get(&terms.target())?;
        let app = terms.app.clone()?;
        let holds = approver.role == Role::ROLE_OWNER
            && terms.node == *self.node
            && terms.action == GrantAction::GRANT_ACTION_OPEN
            && terms.until_revoked
            && terms.target_key == target.channel.digest()
            && terms.role == target.role
            && target.apps.contains(&app)
            && self.config.longest_term(target.role, &app) == Some(Term::UntilRevoked);
        if !holds {
            return None;
        }
        let entry = Entry {
            key: GrantKey {
                client: target.id(),
                app,
            },
            opened_at: from_unix_ms(stored.opened_at_unix_ms),
            approval: envelope,
        };
        let grant = Grant {
            key: entry.key.clone(),
            role: target.role,
            opened_at: entry.opened_at,
            end: End::Revocation,
            approved_by: approver.id(),
        };
        Some((entry, grant))
    }
}

fn decode(content: &[u8]) -> Option<Vec<StoredGrant>> {
    let file: StoredFile = serde_json::from_slice(content).ok()?;
    (file.format == FORMAT && file.grants.len() <= MAX_LIST_ENTRIES).then_some(file.grants)
}

fn encode(entries: &[Entry]) -> Vec<u8> {
    let grants = entries.iter().map(|entry| StoredGrant {
        opened_at_unix_ms: unix_ms(entry.opened_at),
        approval: BASE64.encode(&entry.approval.encode_to_vec()),
    });
    let file = StoredFile {
        format: FORMAT,
        grants: grants.collect(),
    };
    serde_json::to_vec_pretty(&file).expect("a list of grants is valid JSON")
}
