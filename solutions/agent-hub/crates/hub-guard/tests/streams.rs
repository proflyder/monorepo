#![cfg(unix)]

mod support;

use std::time::Duration;

use hub_guard::control::Command;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{ClientFrame, DenyCode, GrantAction, Lock, ReplaceApprovalKey};
use hub_protocol::common::VersionRange;
use hub_protocol::contract::CHANNEL_VERSIONS;
use hub_protocol::frame;
use hub_testing::TestApproval;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;

use support::*;

type AppServer = UnboundedReceiver<DuplexStream>;

async fn everything(mut stream: DuplexStream) -> Vec<u8> {
    let mut content = Vec::new();
    timeout(PATIENCE, stream.read_to_end(&mut content))
        .await
        .expect("closed in time")
        .expect("read");
    content
}

async fn open_stream(node: &TestNode, app: &mut AppServer) -> (TestChannel, DuplexStream) {
    let mut channel = node.connect(phone().seed, 50).await;
    let response = channel.ask(open_app(APP)).await;
    assert!(matches!(response, Response::Opened(_)), "{response:?}");
    let server = app.recv().await.expect("connection");
    (channel, server)
}

async fn echo_once(channel: &mut TestChannel, server: &mut DuplexStream) {
    let mut bytes = [0; 4];
    channel.stream.write_all(b"ping").await.expect("write");
    server.read_exact(&mut bytes).await.expect("read");
    assert_eq!(&bytes, b"ping");
    server.write_all(b"pong").await.expect("write");
    channel.stream.read_exact(&mut bytes).await.expect("read");
    assert_eq!(&bytes, b"pong");
}

#[tokio::test(flavor = "multi_thread")]
async fn bytes_flow_both_ways_and_early_bytes_are_kept() {
    let node = TestNode::start().await;
    let mut app = node.start_app();
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;

    let mut channel = node.connect(phone().seed, 50).await;
    let request = ClientFrame {
        versions: VersionRange::from(CHANNEL_VERSIONS).into(),
        request: Some(open_app(APP).into()),
        ..ClientFrame::default()
    };
    let mut bytes = frame::encode(&request).expect("frame");
    bytes.extend_from_slice(b"early");
    channel.stream.write_all(&bytes).await.expect("write");
    let Response::Opened(opened) = channel.receive().await else {
        panic!("not opened");
    };
    assert_eq!(opened.remaining_s, HOUR);
    let mut server = app.recv().await.expect("connection");
    let mut early = [0; 5];
    server.read_exact(&mut early).await.expect("read");
    assert_eq!(&early, b"early");
    echo_once(&mut channel, &mut server).await;

    let grants = node.command(Command::Grants).await;
    assert!(format!("{grants:?}").contains("open_streams: 1"));
    node.command(Command::Lock).await;
    let log = node.log();
    assert!(
        log.contains(r#""usage":{"streams":1,"to_app_bytes":9,"from_app_bytes":4}"#),
        "{log}"
    );
    assert!(!log.contains("ping") && !log.contains("early"));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_byte_reaches_the_app_without_a_grant() {
    let node = TestNode::start().await;
    let mut app = node.start_app();
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&viewer()).await;
    node.enrol(&assistant()).await;
    let attempt = async |seed: u8, name: &str| {
        let mut channel = node.connect(seed, 50).await;
        channel.send(open_app(name)).await;
        channel.stream.write_all(b"secret").await.expect("write");
        denied(&channel.receive().await)
    };
    for (seed, name, code) in [
        (phone().seed, APP, DenyCode::DENY_CODE_NO_GRANT),
        (viewer().seed, APP, DenyCode::DENY_CODE_NO_GRANT),
        (assistant().seed, APP, DenyCode::DENY_CODE_ROLE_FORBIDDEN),
        (phone().seed, TASKS, DenyCode::DENY_CODE_APP_UNKNOWN),
        (phone().seed, "../x", DenyCode::DENY_CODE_APP_UNKNOWN),
        (99, APP, DenyCode::DENY_CODE_NOT_ENROLLED),
    ] {
        assert_eq!(attempt(seed, name).await, code, "{seed} {name}");
    }
    owner.approve(&phone(), phone().open(HOUR)).await;
    assert_eq!(
        attempt(viewer().seed, APP).await,
        DenyCode::DENY_CODE_NO_GRANT
    );
    node.clock.advance(Duration::from_secs(u64::from(HOUR)));
    assert_eq!(
        attempt(phone().seed, APP).await,
        DenyCode::DENY_CODE_NO_GRANT
    );
    assert!(matches!(
        owner.ask(Lock::default()).await,
        Response::Lock(_)
    ));
    assert_eq!(attempt(phone().seed, APP).await, DenyCode::DENY_CODE_LOCKED);
    assert!(app.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_needs_a_log_and_a_running_app() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    let mut channel = node.connect(phone().seed, 50).await;
    assert_eq!(
        channel.refused(open_app(APP)).await,
        DenyCode::DENY_CODE_APP_UNAVAILABLE
    );
    let mut app = node.start_app();
    node.break_log();
    let mut channel = node.connect(phone().seed, 50).await;
    channel.send(open_app(APP)).await;
    channel.stream.write_all(b"secret").await.expect("write");
    assert_eq!(
        denied(&channel.receive().await),
        DenyCode::DENY_CODE_AUDIT_UNAVAILABLE
    );
    let server = app.recv().await.expect("connection");
    assert!(everything(server).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_to_end_access_closes_live_streams_without_the_relay() {
    let mut endings = tokio::task::JoinSet::new();
    for ending in ["expiry", "close", "revoke", "lock", "change", "damage"] {
        endings.spawn(async move {
            let mut node = TestNode::start().await;
            let mut app = node.start_app();
            let mut owner = node.enrol(&phone()).await;
            owner.approve(&phone(), phone().open(HOUR)).await;
            let (mut channel, mut server) = open_stream(&node, &mut app).await;
            echo_once(&mut channel, &mut server).await;
            node.cut_relay();
            let client = phone().id().to_string();
            match ending {
                "expiry" => node.clock.advance(Duration::from_secs(u64::from(HOUR))),
                "close" => {
                    let app = APP.to_owned();
                    node.command(Command::CloseGrant { client, app }).await;
                }
                "revoke" => {
                    node.command(Command::Revoke { client }).await;
                }
                "lock" => {
                    node.command(Command::Lock).await;
                }
                "change" => node.config.change("8080", "8081"),
                _ => node.config.set("node_name: ["),
            }
            assert!(channel.is_closed().await, "{ending}");
            assert!(everything(server).await.is_empty(), "{ending}");
            assert!(node.access.open_grants().is_empty(), "{ending}");
        });
    }
    while let Some(ended) = endings.join_next().await {
        ended.expect("ended");
    }
}

async fn guest_stream(node: &TestNode, app: &mut AppServer) -> (TestChannel, DuplexStream) {
    let mut channel = node.connect(viewer().seed, 51).await;
    let response = channel.ask(open_app(APP)).await;
    assert!(matches!(response, Response::Opened(_)), "{response:?}");
    let server = app.recv().await.expect("connection");
    (channel, server)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_goes_takes_the_access_it_approved_with_it() {
    for replaced in [false, true] {
        let node = TestNode::start().await;
        let mut app = node.start_app();
        let mut owner = node.enrol(&phone()).await;
        let mut second = node.enrol(&laptop()).await;
        node.enrol(&viewer()).await;
        second.approve(&laptop(), viewer().open(HOUR)).await;
        owner.approve(&phone(), phone().open(HOUR)).await;
        let (mut kept, mut kept_server) = open_stream(&node, &mut app).await;
        let (mut ended, mut ended_server) = guest_stream(&node, &mut app).await;
        echo_once(&mut ended, &mut ended_server).await;

        let client = laptop().id().to_string();
        if replaced {
            let renewed = Device {
                approval: Some(TestApproval::ecdsa(130)),
                ..laptop()
            };
            let command = Command::ReplaceApprovalKey {
                client,
                require_attestation: true,
            };
            let (control, invite) = node.invite(&command).await;
            node.prepare(&mut second, &renewed).await;
            let request = ReplaceApprovalKey {
                secret: invite.secret.to_vec(),
                approval_key: renewed.approval_message().into(),
                approval_attestation: attestation(&invite.secret).into(),
                ..ReplaceApprovalKey::default()
            };
            second.send(request).await;
            confirm(control).await;
        } else {
            node.command(Command::Revoke { client }).await;
        }
        assert!(ended.is_closed().await);
        assert!(everything(ended_server).await.is_empty());
        echo_once(&mut kept, &mut kept_server).await;
        assert_eq!(node.access.open_grants().len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_belongs_to_the_client_that_approved_it_last() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut second = node.enrol(&laptop()).await;
    node.enrol(&viewer()).await;
    owner.approve(&phone(), viewer().open(HOUR)).await;
    let renew = viewer().wish(GrantAction::GRANT_ACTION_RENEW, HOUR);
    second.approve(&laptop(), renew).await;
    let phone = phone().id().to_string();
    node.command(Command::Revoke { client: phone }).await;
    assert_eq!(node.access.open_grants().len(), 1);
    let laptop = laptop().id().to_string();
    node.command(Command::Revoke { client: laptop }).await;
    assert!(node.access.open_grants().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewed_grant_keeps_its_streams() {
    let node = TestNode::start().await;
    let mut app = node.start_app();
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    let (mut channel, mut server) = open_stream(&node, &mut app).await;
    node.clock.advance(Duration::from_secs(3000));
    let renew = phone().wish(GrantAction::GRANT_ACTION_RENEW, HOUR);
    owner.approve(&phone(), renew).await;
    node.clock.advance(Duration::from_secs(3000));
    node.access.enforce();
    echo_once(&mut channel, &mut server).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_wakes_after_the_deadline_passes_no_byte() {
    let node = TestNode::start().await;
    let mut app = node.start_app();
    let mut owner = node.enrol(&phone()).await;
    for _ in 0..10 {
        owner.approve(&phone(), phone().open(HOUR)).await;
        let (mut channel, server) = open_stream(&node, &mut app).await;
        node.clock.advance(Duration::from_secs(9 * 3600));
        let _ = channel.stream.write_all(b"late").await;
        assert!(everything(server).await.is_empty());
        assert!(channel.is_closed().await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_that_races_the_deadline_carries_nothing_after_it() {
    let node = TestNode::start().await;
    let mut app = node.start_app();
    let mut owner = node.enrol(&phone()).await;
    for round in 0..60 {
        owner.approve(&phone(), phone().open(60)).await;
        let mut channel = node.connect(phone().seed, 50).await;
        channel.send(open_app(APP)).await;
        for _ in 0..round {
            tokio::task::yield_now().await;
        }
        node.clock.advance(Duration::from_secs(60));
        let _ = channel.stream.write_all(b"late").await;
        if let Some(answer) = channel.receive_frame().await {
            match answer.response.expect("response") {
                Response::Opened(_) => assert!(channel.is_closed().await),
                refused => assert_eq!(denied(&refused), DenyCode::DENY_CODE_NO_GRANT),
            }
        }
        while let Ok(server) = app.try_recv() {
            assert!(everything(server).await.is_empty());
        }
    }
}
