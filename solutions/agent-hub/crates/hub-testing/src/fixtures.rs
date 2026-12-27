mod frames;

use buffa::{Enumeration as _, Message as _};
use hub_identity::signer::Signer as _;
use hub_protocol::channel::{
    ClientFrame, Denied, DenyCode, GrantAction, GuardFrame, OpenApp, Opened, Role, SignedEnvelope,
};
use hub_protocol::contract::{
    ATTESTATION_CHALLENGE_LABEL, CHANNEL_ALPN, CHANNEL_EXPORTER_LABEL, CHANNEL_VERSIONS,
    ENROLMENT_CODE_LABEL, GRANT_PAYLOAD_TYPE, INVITE_PREFIX, JOIN_PAYLOAD_TYPE,
    KEY_COMMITMENT_LABEL, MAX_FRAME_BYTES, MAX_GRANT_SECONDS, SERVER_NAME_SUFFIX, TUNNEL_ALPN,
    TUNNEL_EXPORTER_LABEL, TUNNEL_VERSIONS,
};
use hub_protocol::dsse::pre_authentication_encoding;
use hub_protocol::enrolment::{EnrolmentKeys, Invite, attestation_challenge};
use hub_protocol::frame;
use hub_protocol::key::{AppId, ClientId, NodeId, PublicKey};
use hub_protocol::statement::GrantTerms;
use hub_protocol::tunnel::{NodeFrame, RelayFrame, RelayHello};
use serde_json::{Value, json};

use crate::{TestApproval, TestSigner, signal, signer};

const NODE_SEED: u8 = 11;
const CHANNEL_SEED: u8 = 12;
const APPROVAL_SEED: u8 = 13;
const EXPORTER: [u8; 32] = [0x5e; 32];
const CHANNEL_VERSION: u32 = 2;

#[must_use]
pub fn node_key() -> TestSigner {
    signer(NODE_SEED)
}

#[must_use]
pub fn channel_key() -> TestSigner {
    signer(CHANNEL_SEED)
}

#[must_use]
pub fn terms() -> GrantTerms {
    let channel = channel_key().public_key().digest();
    GrantTerms {
        node: NodeId::from(node_key().public_key().digest()),
        client: ClientId::from(channel),
        target_key: channel,
        app: Some(AppId::parse("terminal").expect("application")),
        role: Role::ROLE_OWNER,
        action: GrantAction::GRANT_ACTION_OPEN,
        duration_s: 3600,
        until_revoked: false,
        nonce: [0xa1; 32],
        tls_exporter: EXPORTER,
        policy_revision: 7,
    }
}

#[must_use]
pub fn lasting_terms() -> GrantTerms {
    GrantTerms {
        app: Some(AppId::parse("tasks").expect("application")),
        role: Role::ROLE_ASSISTANT,
        duration_s: 0,
        until_revoked: true,
        ..terms()
    }
}

#[must_use]
pub fn statement() -> Vec<u8> {
    terms().encode().expect("statement")
}

#[must_use]
pub fn contract() -> Value {
    json!({
        "constants": constants(),
        "keys": keys(),
        "enrolment": enrolment(),
        "statement": statement_case(&terms()),
        "lasting_statement": statement_case(&lasting_terms()),
        "rejected_statements": rejected_statements(),
        "envelopes": envelopes(),
        "frames": frame_cases(),
        "rejected_frames": rejected_frames(),
        "versions": versions(),
    })
}

fn constants() -> Value {
    json!({
        "channel_alpn": CHANNEL_ALPN,
        "tunnel_alpn": TUNNEL_ALPN,
        "server_name_suffix": SERVER_NAME_SUFFIX,
        "channel_exporter_label": CHANNEL_EXPORTER_LABEL,
        "tunnel_exporter_label": TUNNEL_EXPORTER_LABEL,
        "grant_payload_type": GRANT_PAYLOAD_TYPE,
        "join_payload_type": JOIN_PAYLOAD_TYPE,
        "invite_prefix": INVITE_PREFIX,
        "enrolment_code_label": ENROLMENT_CODE_LABEL,
        "key_commitment_label": KEY_COMMITMENT_LABEL,
        "attestation_challenge_label": ATTESTATION_CHALLENGE_LABEL,
        "max_frame_bytes": MAX_FRAME_BYTES,
        "max_grant_seconds": MAX_GRANT_SECONDS,
    })
}

fn keys() -> Value {
    let describe = |key: &PublicKey| {
        json!({
            "spki": hex::encode(key.spki()),
            "sha256": hex::encode(key.digest().as_bytes()),
            "id": ClientId::from(key.digest()).as_str(),
        })
    };
    json!({
        "node": describe(node_key().public_key()),
        "channel": describe(channel_key().public_key()),
        "approval": describe(signer(APPROVAL_SEED).public_key()),
    })
}

fn enrolment() -> Value {
    let (node, channel, approval) = (node_key(), channel_key(), signer(APPROVAL_SEED));
    let secret = [0x42; 16];
    let nonce = [0x24; 32];
    let approval = approval.public_key();
    let keys = |approval| EnrolmentKeys {
        node: node.public_key(),
        channel: channel.public_key(),
        approval,
    };
    let (with_approval, without) = (keys(Some(approval)), keys(None));
    let invite = Invite {
        node_key: node.public_key().digest(),
        relay_address: "192.0.2.10:7443".to_owned(),
        secret,
    };
    let text = invite.to_text();
    json!({
        "invite": text,
        "relay_address": invite.relay_address,
        "secret": hex::encode(secret),
        "attestation_challenge": hex::encode(attestation_challenge(&secret)),
        "nonce": hex::encode(nonce),
        "commitment": hex::encode(with_approval.commitment()),
        "commitment_without_approval": hex::encode(without.commitment()),
        "code": with_approval.confirmation_code(&nonce),
        "code_without_approval_key": without.confirmation_code(&nonce),
        "rejected_invites": [
            "",
            INVITE_PREFIX,
            &text[..text.len() - 1],
            format!("{text}AA"),
            text.replace(INVITE_PREFIX, "agenthub2:"),
        ],
    })
}

fn statement_case(terms: &GrantTerms) -> Value {
    let payload = terms.encode().expect("statement");
    json!({
        "node_id": terms.node.as_str(),
        "client_id": terms.client.as_str(),
        "target_client_id": terms.target().as_str(),
        "app_id": terms.app.as_ref().map(AppId::as_str),
        "role": terms.role.proto_name(),
        "action": "GRANT_ACTION_OPEN",
        "duration_s": terms.duration_s,
        "until_revoked": terms.until_revoked,
        "tls_exporter": hex::encode(terms.tls_exporter),
        "payload": hex::encode(&payload),
        "signed_bytes": hex::encode(pre_authentication_encoding(GRANT_PAYLOAD_TYPE, &payload)),
    })
}

fn rejected_statements() -> Value {
    let valid = statement();
    let with = |suffix: &[u8]| hex::encode([&valid[..], suffix].concat());
    let missing_target = hub_protocol::channel::GrantStatement {
        node_id: terms().node.to_string(),
        client_id: terms().client.to_string(),
        ..hub_protocol::channel::GrantStatement::default()
    };
    json!([
        {"name": "unknown field", "payload": with(&[0x78, 1])},
        {"name": "repeated field", "payload": with(&[0x40, 1])},
        {"name": "zero duration", "payload": with(&[0x40, 0])},
        {"name": "an owner until revoked", "payload": with(&[0x60, 1])},
        {"name": "truncated", "payload": hex::encode(&valid[..valid.len() - 1])},
        {"name": "missing fields", "payload": hex::encode(missing_target.encode_to_vec())},
        {"name": "empty", "payload": ""},
    ])
}

#[must_use]
pub fn envelope_cases() -> Vec<(&'static str, bool, SignedEnvelope)> {
    let ecdsa = TestApproval::ecdsa(APPROVAL_SEED);
    let webauthn = TestApproval::webauthn(APPROVAL_SEED);
    let sign = |approval: &TestApproval, payload_type: &str, payload: &[u8]| {
        approval.sign(payload_type, payload).expect("signature")
    };
    let longer = GrantTerms {
        duration_s: 7200,
        ..terms()
    }
    .encode()
    .expect("statement");
    let valid = sign(&ecdsa, GRANT_PAYLOAD_TYPE, &statement());
    let altered = SignedEnvelope {
        payload: longer,
        ..valid.clone()
    };
    let signed = pre_authentication_encoding(GRANT_PAYLOAD_TYPE, &statement());
    let unverified = SignedEnvelope {
        signature: Some(
            webauthn
                .assertion(&signed, 0b0001)
                .expect("assertion")
                .into(),
        ),
        ..valid.clone()
    };
    let synced = SignedEnvelope {
        signature: Some(
            webauthn
                .assertion(&signed, 0b1101)
                .expect("assertion")
                .into(),
        ),
        ..valid.clone()
    };
    let relabelled = SignedEnvelope {
        payload_type: GRANT_PAYLOAD_TYPE.to_owned(),
        ..sign(&ecdsa, JOIN_PAYLOAD_TYPE, &statement())
    };
    vec![
        ("ecdsa", true, valid),
        (
            "webauthn",
            true,
            sign(&webauthn, GRANT_PAYLOAD_TYPE, &statement()),
        ),
        ("altered payload", false, altered),
        (
            "wrong payload type",
            false,
            sign(&ecdsa, JOIN_PAYLOAD_TYPE, &statement()),
        ),
        ("signature over another payload type", false, relabelled),
        (
            "another key",
            false,
            sign(&TestApproval::ecdsa(99), GRANT_PAYLOAD_TYPE, &statement()),
        ),
        ("webauthn without user verification", false, unverified),
        ("webauthn with a synced key", false, synced),
    ]
}

fn envelopes() -> Value {
    envelope_cases()
        .into_iter()
        .map(|(name, valid, envelope)| {
            json!({
                "name": name,
                "valid": valid,
                "envelope": hex::encode(envelope.encode_to_vec()),
            })
        })
        .collect()
}

fn open_app() -> ClientFrame {
    ClientFrame {
        versions: buffa::MessageField::some(CHANNEL_VERSIONS.into()),
        request_id: 1,
        request: Some(
            OpenApp {
                app_id: "terminal".to_owned(),
                ..OpenApp::default()
            }
            .into(),
        ),
        ..ClientFrame::default()
    }
}

fn frame_cases() -> Value {
    let opened = GuardFrame {
        version: CHANNEL_VERSION,
        request_id: 1,
        response: Some(
            Opened {
                remaining_s: 3600,
                ..Opened::default()
            }
            .into(),
        ),
        ..GuardFrame::default()
    };
    let denied = GuardFrame {
        version: CHANNEL_VERSION,
        request_id: 2,
        response: Some(
            Denied {
                code: DenyCode::DENY_CODE_NO_GRANT.into(),
                ..Denied::default()
            }
            .into(),
        ),
        ..GuardFrame::default()
    };
    let hello = RelayFrame {
        body: Some(
            RelayHello {
                versions: buffa::MessageField::some(TUNNEL_VERSIONS.into()),
                ..RelayHello::default()
            }
            .into(),
        ),
        ..RelayFrame::default()
    };
    let node_signal = NodeFrame {
        body: Some(signal(&terms().node).into()),
        ..NodeFrame::default()
    };
    let bytes = |frame: Result<Vec<u8>, frame::FrameError>| hex::encode(frame.expect("frame"));
    let mut cases = vec![
        json!({"name": "open app", "message": "ClientFrame", "frame": bytes(frame::encode(&open_app()))}),
        json!({"name": "opened", "message": "GuardFrame", "frame": bytes(frame::encode(&opened))}),
        json!({"name": "denied", "message": "GuardFrame", "frame": bytes(frame::encode(&denied))}),
        json!({"name": "relay hello", "message": "RelayFrame", "frame": bytes(frame::encode(&hello))}),
        json!({"name": "signal", "message": "NodeFrame", "frame": bytes(frame::encode(&node_signal))}),
    ];
    cases.extend(frames::added());
    Value::Array(cases)
}

fn rejected_frames() -> Value {
    let valid = frame::encode(&open_app()).expect("frame");
    let oversized = u32::try_from(MAX_FRAME_BYTES + 1)
        .expect("length")
        .to_be_bytes();
    json!([
        {"name": "oversized", "error": "TooLarge", "frame": hex::encode(oversized)},
        {"name": "empty body", "error": "Empty", "frame": "00000000"},
        {"name": "short prefix", "error": "Truncated", "frame": "000000"},
        {
            "name": "truncated body",
            "error": "Truncated",
            "frame": hex::encode(&valid[..valid.len() - 1]),
        },
        {
            "name": "trailing byte",
            "error": "Trailing",
            "frame": hex::encode([&valid[..], &[0]].concat()),
        },
        {"name": "not a message", "error": "Malformed", "frame": "00000002ffff"},
    ])
}

fn versions() -> Value {
    json!([
        {"ours": [1, 1], "theirs": [1, 1], "version": 1},
        {"ours": [1, 2], "theirs": [1, 1], "version": 1},
        {"ours": [1, 3], "theirs": [2, 5], "version": 3},
        {"ours": [1, 1], "theirs": [2, 3], "version": null},
        {"ours": [3, 4], "theirs": [1, 2], "version": null},
        {"ours": [1, 1], "theirs": [0, 1], "version": null},
        {"ours": [1, 1], "theirs": [2, 1], "version": null},
    ])
}
