use hub_protocol::channel::Role;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _,
};

const MAX_LINE_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleName {
    Owner,
    Viewer,
    Assistant,
}

impl From<RoleName> for Role {
    fn from(role: RoleName) -> Self {
        match role {
            RoleName::Owner => Self::ROLE_OWNER,
            RoleName::Viewer => Self::ROLE_VIEWER,
            RoleName::Assistant => Self::ROLE_ASSISTANT,
        }
    }
}

impl From<Role> for RoleName {
    fn from(role: Role) -> Self {
        match role {
            Role::ROLE_OWNER => Self::Owner,
            Role::ROLE_VIEWER => Self::Viewer,
            Role::ROLE_ASSISTANT | Role::ROLE_UNSPECIFIED => Self::Assistant,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Status,
    Clients,
    Grants,
    Enrol {
        name: String,
        role: RoleName,
        apps: Vec<String>,
        require_attestation: bool,
    },
    ReplaceApprovalKey {
        client: String,
        require_attestation: bool,
    },
    Confirm,
    CloseGrant {
        client: String,
        app: String,
    },
    Revoke {
        client: String,
    },
    RevokeAll,
    Lock,
    Unlock,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInfo {
    pub node_id: String,
    pub node_name: String,
    pub relay_address: String,
    pub locked: bool,
    pub ready: bool,
    pub clients: usize,
    pub open_grants: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub id: String,
    pub name: String,
    pub role: RoleName,
    pub apps: Vec<String>,
    pub last_seen_unix_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantInfo {
    pub client: String,
    pub app: String,
    pub remaining_s: Option<u32>,
    pub open_streams: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrolmentStep {
    Invite {
        text: String,
        valid_s: u64,
    },
    Candidate {
        client: String,
        code: String,
        attested: bool,
    },
    Finished {
        client: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Done,
    Error(String),
    Status(NodeInfo),
    Clients(Vec<ClientInfo>),
    Grants(Vec<GrantInfo>),
    Closed { was_open: bool },
    Revoked { clients: usize },
    Locked { closed_grants: u32 },
    Enrolment(EnrolmentStep),
}

pub async fn read<T, R>(reader: &mut R) -> std::io::Result<Option<T>>
where
    T: DeserializeOwned,
    R: AsyncBufRead + Unpin,
{
    let mut line = String::new();
    let read = reader.take(MAX_LINE_BYTES).read_line(&mut line).await?;
    if read == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|_| std::io::ErrorKind::InvalidData.into())
}

pub async fn write<T, W>(writer: &mut W, message: &T) -> std::io::Result<()>
where
    T: Serialize + Sync,
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}
