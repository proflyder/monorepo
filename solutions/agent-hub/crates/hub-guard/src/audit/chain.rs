use std::time::Duration;

use buffa::Enumeration as _;
use data_encoding::BASE64;
use hub_policy::{AuditEvent, Usage};
use hub_protocol::channel::{AuditAction, DenyCode};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};

use crate::unix_ms;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChainError {
    #[error("the line is not an audit record")]
    Form,
    #[error("the record was changed")]
    Hash,
    #[error("the record does not follow the one before it")]
    Order,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub sequence: u64,
    pub hash: [u8; 32],
}

impl Head {
    pub const START: Self = Self {
        sequence: 0,
        hash: [0; 32],
    };
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEvent {
    pub at_unix_ms: i64,
    pub action: String,
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<StoredUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredUsage {
    pub streams: u64,
    pub to_app_bytes: u64,
    pub from_app_bytes: u64,
}

impl From<Usage> for StoredUsage {
    fn from(usage: Usage) -> Self {
        Self {
            streams: usage.streams,
            to_app_bytes: usage.to_app_bytes,
            from_app_bytes: usage.from_app_bytes,
        }
    }
}

impl StoredEvent {
    #[must_use]
    pub fn action(&self) -> AuditAction {
        AuditAction::from_proto_name(&self.action).unwrap_or_default()
    }

    #[must_use]
    pub fn deny_code(&self) -> DenyCode {
        self.deny_code
            .as_deref()
            .and_then(DenyCode::from_proto_name)
            .unwrap_or_default()
    }
}

impl From<AuditEvent> for StoredEvent {
    fn from(event: AuditEvent) -> Self {
        Self {
            at_unix_ms: unix_ms(event.at),
            action: event.action.proto_name().to_owned(),
            allowed: event.outcome.is_ok(),
            deny_code: event.outcome.err().map(|code| code.proto_name().to_owned()),
            client: event.client.map(|client| client.to_string()),
            client_name: event.client_name,
            target: event.target.map(|target| target.to_string()),
            app: event.app.map(|app| app.to_string()),
            duration_s: event.duration.as_ref().map(Duration::as_secs),
            usage: event.usage.map(StoredUsage::from),
            repeated: (event.repeated > 0).then_some(event.repeated),
            evidence: event.evidence.map(|evidence| BASE64.encode(&evidence)),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Link<E> {
    sequence: u64,
    previous: String,
    #[serde(flatten)]
    event: E,
}

#[derive(Serialize, Deserialize)]
struct Line<'a> {
    hash: String,
    #[serde(borrow)]
    record: &'a RawValue,
}

pub fn append(head: Head, event: StoredEvent) -> (String, Head) {
    let sequence = head.sequence + 1;
    let link = Link {
        sequence,
        previous: hex::encode(head.hash),
        event,
    };
    let record = serde_json::value::to_raw_value(&link).expect("an audit record is valid JSON");
    let hash: [u8; 32] = Sha256::digest(record.get()).into();
    let mut line = serde_json::to_string(&Line {
        hash: hex::encode(hash),
        record: &record,
    })
    .expect("an audit line is valid JSON");
    line.push('\n');
    (line, Head { sequence, hash })
}

pub fn read(line: &str) -> Result<(Head, StoredEvent, [u8; 32]), ChainError> {
    let line: Line<'_> = serde_json::from_str(line).map_err(|_| ChainError::Form)?;
    let hash: [u8; 32] = Sha256::digest(line.record.get()).into();
    if line.hash != hex::encode(hash) {
        return Err(ChainError::Hash);
    }
    let link: Link<StoredEvent> =
        serde_json::from_str(line.record.get()).map_err(|_| ChainError::Form)?;
    let mut previous = [0; 32];
    hex::decode_to_slice(&link.previous, &mut previous).map_err(|_| ChainError::Form)?;
    let head = Head {
        sequence: link.sequence,
        hash,
    };
    Ok((head, link.event, previous))
}

pub fn follow(before: Option<Head>, line: &str) -> Result<Head, ChainError> {
    let (head, _, previous) = read(line)?;
    let follows = before.map_or_else(
        || head.sequence > 1 || (head.sequence == 1 && previous == Head::START.hash),
        |before| before.sequence + 1 == head.sequence && before.hash == previous,
    );
    if follows {
        Ok(head)
    } else {
        Err(ChainError::Order)
    }
}
