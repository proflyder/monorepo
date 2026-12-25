use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{
    APP, Channel, client_frame, denial, echo, is_cut, open_app, phone, viewer,
};
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{CANARY, HOUR, contains, logs};
use hub_guard::control::{Command, ControlClient};
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{ClientFrame, DenyCode, GetNodeStatus, GuardFrame};
use hub_protocol::common::VersionRange;
use hub_protocol::contract::CHANNEL_VERSIONS;
use hub_protocol::frame;
use hub_testing::fixtures;
use hub_transport::tls::Secured;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;

type Damage = fn(&Path);

struct Lab {
    node: TestNode,
    _relay: RelayProcess,
}

async fn lab() -> Lab {
    let relay = RelayProcess::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = TestNode::join(&relay, app, NodeClock::manual()).await;
    Lab {
        node,
        _relay: relay,
    }
}

async fn exchange(node: &TestNode, bytes: &[u8]) -> GuardFrame {
    let mut stream: Secured<TcpStream> = node.dial(&phone()).await.into_stream();
    stream.write_all(bytes).await.expect("write");
    stream.flush().await.expect("flush");
    Channel::new(stream).frame().await.expect("an answer")
}

fn with_versions(min: u32, max: u32) -> ClientFrame {
    let versions = VersionRange {
        min,
        max,
        ..VersionRange::default()
    };
    ClientFrame {
        versions: versions.into(),
        ..client_frame(GetNodeStatus::default())
    }
}

fn prolonged(frame: &ClientFrame, extra: &[u8]) -> Vec<u8> {
    let encoded = frame::encode(frame).expect("frame");
    let body = [&encoded[4..], extra].concat();
    let length = u32::try_from(body.len()).expect("length");
    [&length.to_be_bytes()[..], &body].concat()
}

#[tokio::test(flavor = "multi_thread")]
async fn newer_and_older_clients_agree_on_a_version_or_learn_the_range() {
    let Lab { node, _relay } = lab().await;
    node.enrol(&phone()).await;
    let ours = CHANNEL_VERSIONS;
    let bytes = frame::encode(&with_versions(1, 9)).expect("frame");
    let answer = exchange(&node, &bytes).await;
    assert_eq!(answer.version, VersionRange::from(ours).max);
    assert!(matches!(answer.response, Some(Response::NodeStatus(_))));
    let bytes = frame::encode(&with_versions(8, 9)).expect("frame");
    let answer = exchange(&node, &bytes).await;
    let Some(Response::Denied(denied)) = answer.response else {
        panic!("not refused");
    };
    assert_eq!(denied.code, DenyCode::DENY_CODE_VERSION_UNSUPPORTED);
    let supported = denied.supported.as_option().expect("a range").clone();
    assert_eq!(supported, VersionRange::from(ours));
}

#[tokio::test(flavor = "multi_thread")]
async fn fields_and_requests_of_a_later_version_do_no_harm() {
    const UNKNOWN_FIELD: &[u8] = &[0xf8, 0x3f, 1];
    const UNKNOWN_REQUEST: &[u8] = &[0xf2, 0x3f, 0];
    let Lab { node, _relay } = lab().await;
    node.enrol(&phone()).await;
    let known = client_frame(GetNodeStatus::default());
    let answer = exchange(&node, &prolonged(&known, UNKNOWN_FIELD)).await;
    assert!(matches!(answer.response, Some(Response::NodeStatus(_))));
    let unknown = ClientFrame {
        request: None,
        ..known
    };
    let answer = exchange(&node, &prolonged(&unknown, UNKNOWN_REQUEST)).await;
    let code = denial(&answer.response.expect("a response"));
    assert_eq!(code, DenyCode::DENY_CODE_REQUEST_UNSUPPORTED);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_understands_the_golden_frame() {
    let Lab { node, _relay } = lab().await;
    node.enrol(&phone()).await;
    let contract = fixtures::contract();
    let golden = &contract["frames"][0];
    assert_eq!(golden["name"], "open app");
    let bytes = hex::decode(golden["frame"].as_str().expect("text")).expect("bytes");
    let answer = exchange(&node, &bytes).await;
    let code = denial(&answer.response.expect("a response"));
    assert_eq!(code, DenyCode::DENY_CODE_NO_GRANT);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_decision_is_logged_without_content_or_secrets() {
    logs::record();
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    let (_control, invite) = node.invite(&viewer()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    let mut stream = node.dial(&phone()).await.open(APP).await;
    echo(&mut stream, CANARY).await;
    drop(stream);
    node.app.until("it closes", |seen| seen.open == 0).await;
    let mut refused = node.dial(&phone()).await;
    refused.refused(open_app("notes")).await;
    node.command(Command::Lock).await;
    node.command(Command::Unlock).await;
    let client = phone().id().to_string();
    node.command(Command::Revoke { client }).await;

    let audit = node.audit();
    for action in [
        "AUDIT_ACTION_ENROL",
        "AUDIT_ACTION_OPEN_GRANT",
        "AUDIT_ACTION_OPEN_APP",
        "AUDIT_ACTION_CLOSE_GRANT",
        "AUDIT_ACTION_LOCK",
        "AUDIT_ACTION_UNLOCK",
        "AUDIT_ACTION_REVOKE_CLIENT",
    ] {
        assert!(audit.contains(action), "{action}");
    }
    let refusal = audit.lines().find(|line| line.contains("\"notes\""));
    assert!(refusal.is_some_and(|line| line.contains("DENY_CODE_NO_GRANT")));
    let recorded = logs::recorded();
    assert!(!recorded.is_empty());
    let secret = data_encoding::HEXLOWER.encode(&invite.secret);
    for kept in [audit.as_bytes(), &recorded] {
        for hidden in [CANARY, &invite.secret, secret.as_bytes()] {
            assert!(!contains(kept, hidden));
        }
    }
}

fn mode(path: &Path) -> u32 {
    let metadata = std::fs::metadata(path).expect("metadata");
    metadata.permissions().mode() & 0o777
}

#[tokio::test(flavor = "multi_thread")]
async fn guard_files_are_closed_to_other_accounts() {
    let Lab { node, _relay } = lab().await;
    node.enrol(&phone()).await;
    assert_eq!(mode(&node.folder().join("audit")), 0o700);
    for file in ["node.key", "tunnel.key", "clients.json", "control.sock"] {
        assert_eq!(mode(&node.folder().join(file)), 0o600, "{file}");
    }
    assert_eq!(mode(&node.folder().join("tasks.tasks.sock")), 0o660);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_control_socket_answers_only_the_administrator() {
    let relay = RelayProcess::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let mut node = TestNode::join(&relay, app, NodeClock::manual()).await;
    node.stop().await;
    node.administrator_offset = 1;
    node.run().await.expect("guard");
    let control = ControlClient::connect(&node.folder().join("control.sock")).await;
    let answer = match control {
        Ok(mut control) => control.call(&Command::Status).await.ok(),
        Err(_) => None,
    };
    assert_eq!(answer, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_configuration_closes_access() {
    let Lab { node, _relay } = lab().await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    let mut stream = node.dial(&phone()).await.open(APP).await;
    echo(&mut stream, b"before").await;
    node.config.change("node_name: lab", "node_name: [");
    assert!(is_cut(&mut stream).await);
    assert_eq!(node.open_grants().await, 0);
    node.app.until("it closes", |seen| seen.open == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guard_does_not_start_from_damaged_state() {
    let relay = RelayProcess::start().await;
    let damage: [(&str, Damage); 5] = [
        ("audit", |folder| {
            let audit = folder.join("audit/audit-00000000000000000001.jsonl");
            let text = std::fs::read_to_string(&audit).expect("records");
            std::fs::write(audit, text.replacen("device-1", "device-2", 1)).expect("written");
        }),
        ("clients", |folder| {
            std::fs::write(folder.join("clients.json"), "{").expect("written");
        }),
        ("node key", |folder| {
            std::fs::write(folder.join("node.key"), "key").expect("written");
        }),
        ("open folder", |folder| {
            let open = std::fs::Permissions::from_mode(0o777);
            std::fs::set_permissions(folder, open).expect("mode");
        }),
        ("open key", |folder| {
            let open = std::fs::Permissions::from_mode(0o644);
            std::fs::set_permissions(folder.join("node.key"), open).expect("mode");
        }),
    ];
    for (name, damage) in damage {
        let app = RecordingApp::start(Manner::Echo).await;
        let mut node = TestNode::join(&relay, app, NodeClock::manual()).await;
        node.enrol(&phone()).await;
        node.stop().await;
        node.run().await.expect("it starts from good state");
        node.stop().await;
        damage(node.folder());
        assert!(node.run().await.is_err(), "{name}");
    }
}
