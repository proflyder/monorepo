use crate::version::Versions;

pub const CHANNEL_VERSIONS: Versions = Versions::new(2, 2);
pub const TUNNEL_VERSIONS: Versions = Versions::new(1, 1);
pub const ADAPTER_VERSIONS: Versions = Versions::new(2, 2);

pub const CHANNEL_ALPN: &str = "hub-channel/1";
pub const TUNNEL_ALPN: &str = "hub-tunnel/1";
pub const SERVER_NAME_SUFFIX: &str = ".hub.internal";

pub const CHANNEL_EXPORTER_LABEL: &str = "EXPERIMENTAL agent-hub channel v1";
pub const TUNNEL_EXPORTER_LABEL: &str = "EXPERIMENTAL agent-hub tunnel v1";

pub const GRANT_PAYLOAD_TYPE: &str = "application/vnd.agent-hub.grant-statement.v1+protobuf";
pub const JOIN_PAYLOAD_TYPE: &str = "application/vnd.agent-hub.join-statement.v1+protobuf";

pub const WEBAUTHN_RP_ID: &str = "hub.internal";
pub const WEBAUTHN_ORIGIN: &str = "https://hub.internal";

pub const INVITE_PREFIX: &str = "agenthub1:";
pub const ENROLMENT_CODE_LABEL: &str = "agent-hub enrolment code v2";
pub const KEY_COMMITMENT_LABEL: &str = "agent-hub key commitment v1";
pub const ATTESTATION_CHALLENGE_LABEL: &str = "agent-hub attestation challenge v1";

pub const MAX_FRAME_BYTES: usize = 16 * 1024;
pub const EXPORTER_BYTES: usize = 32;
pub const NONCE_BYTES: usize = 32;
pub const JOIN_TOKEN_BYTES: usize = 32;
pub const ENROLMENT_SECRET_BYTES: usize = 16;
pub const ENROLMENT_NONCE_BYTES: usize = 32;
pub const KEY_COMMITMENT_BYTES: usize = 32;
pub const SIGNAL_ID_BYTES: usize = 16;
pub const SIGNAL_REF_BYTES: usize = 16;
pub const MAX_APP_ID_CHARS: usize = 32;
pub const MAX_NAME_BYTES: usize = 64;
pub const MAX_RELAY_ADDRESS_CHARS: usize = 255;
pub const MAX_GRANT_SECONDS: u32 = 30 * 24 * 60 * 60;
pub const MAX_LIST_ENTRIES: usize = 64;
pub const MAX_HISTORY_PAGE: u32 = 32;
pub const MAX_TASK_TEXT_BYTES: usize = 12 * 1024;
pub const MAX_TASK_RESULT_CHARS: usize = 2000;
pub const MAX_IDEMPOTENCY_KEY_CHARS: usize = 64;
pub const MAX_TASK_TITLE_CHARS: usize = 200;
pub const MAX_AGENT_FIELD_CHARS: usize = 64;
