#![cfg(unix)]

mod support;

use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    AuditAction, ClientFrame, ClockFault, DenyCode, GetNodeStatus, ListClients, ListGrants,
    ListHistory, Role,
};
use hub_protocol::common::VersionRange;
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use support::*;

fn status_frame(versions: Option<(u32, u32)>) -> ClientFrame {
    let versions = versions.map(|(min, max)| VersionRange {
        min,
        max,
        ..VersionRange::default()
    });
    ClientFrame {
        versions: versions.into(),
        request_id: 7,
        request: Some(GetNodeStatus::default().into()),
        ..ClientFrame::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_without_a_common_version_learns_the_supported_ones() {
    let node = TestNode::start().await;
    node.enrol(&phone()).await;
    for (versions, code) in [
        (Some((90, 91)), DenyCode::DENY_CODE_VERSION_UNSUPPORTED),
        (Some((2, 1)), DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
        (None, DenyCode::DENY_CODE_PROTOCOL_VIOLATION),
    ] {
        let mut channel = node.connect(phone().seed, 1).await;
        channel.send_frame(&status_frame(versions)).await;
        let frame = channel.receive_frame().await.expect("frame");
        assert_eq!(frame.request_id, 7);
        let Some(Response::Denied(refused)) = frame.response else {
            panic!("not refused");
        };
        assert_eq!(refused.code, code);
        assert_eq!(
            refused.supported.as_option().is_some(),
            code == DenyCode::DENY_CODE_VERSION_UNSUPPORTED
        );
        assert!(channel.is_closed().await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_or_misplaced_frame_ends_the_connection() {
    let node = TestNode::start().await;
    node.enrol(&phone()).await;
    let violation = DenyCode::DENY_CODE_PROTOCOL_VIOLATION;
    for bytes in [&[0xff; 4][..], &[0, 0, 0, 3, 0xff, 0xff, 0xff]] {
        let mut channel = node.connect(phone().seed, 1).await;
        channel.stream.write_all(bytes).await.expect("write");
        let answer = channel.receive_frame().await.expect("frame");
        assert_eq!(denied(&answer.response.expect("response")), violation);
        assert!(channel.is_closed().await);
    }

    let mut channel = node.connect(phone().seed, 1).await;
    channel.status().await;
    assert_eq!(channel.refused(open_app(APP)).await, violation);
    assert!(channel.is_closed().await);

    let mut channel = node.connect(phone().seed, 1).await;
    let mut unknown = status_frame(Some((1, 1)));
    unknown.request = None;
    channel.send_frame(&unknown).await;
    let answer = channel.receive_frame().await.expect("frame");
    assert_eq!(
        denied(&answer.response.expect("response")),
        DenyCode::DENY_CODE_REQUEST_UNSUPPORTED
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn random_bytes_never_stop_the_guard() {
    let node = TestNode::start().await;
    node.enrol(&phone()).await;
    for round in 0_u32..300 {
        let noise: Vec<u8> = (0_u32..4)
            .flat_map(|part| Sha256::digest([round.to_be_bytes(), part.to_be_bytes()].concat()))
            .collect();
        let length = 1 + usize::try_from(round).expect("length") % noise.len();
        let mut body = u32::try_from(length)
            .expect("length")
            .to_be_bytes()
            .to_vec();
        body.extend_from_slice(&noise[..length]);
        let seed = if round % 2 == 0 { phone().seed } else { 99 };
        let mut channel = node.connect(seed, 1).await;
        let _ = channel.stream.write_all(&body).await;
        drop(channel);
    }
    let mut channel = node.connect(phone().seed, 1).await;
    node.clock.advance(Duration::from_secs(60));
    assert!(!channel.status().await.locked);
    assert!(node.access.open_grants().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_gets_one_answer_and_few_places() {
    let node = TestNode::start().await;
    let mut stranger = node.connect(99, 1).await;
    assert_eq!(
        stranger.refused(ListGrants::default()).await,
        DenyCode::DENY_CODE_NOT_ENROLLED
    );
    assert!(stranger.is_closed().await);
    assert!(node.connect(0, 1).await.is_closed().await);

    let mut waiting = tokio::task::JoinSet::new();
    for _ in 0..17 {
        let mut channel = node.connect(99, 1).await;
        waiting.spawn(async move { channel.receive_frame().await });
    }
    let first = waiting.join_next().await.expect("one").expect("joined");
    assert_eq!(
        denied(&first.expect("frame").response.expect("response")),
        DenyCode::DENY_CODE_LIMIT_REACHED
    );
    assert_eq!(waiting.len(), 16);
    waiting.abort_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_sees_what_its_role_allows() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    let mut guest = node.enrol(&viewer()).await;
    let status = guest.status().await;
    assert_eq!(role(&status), Role::ROLE_VIEWER);
    assert_eq!(status.node_name, "lab");
    assert_eq!(status.node_id, node_id(&node).to_string());
    assert_eq!(status.apps.len(), 1);
    assert_eq!(status.apps[0].max_duration_s, HOUR);
    assert!(status.assistant_apps.is_empty());
    let assistant = node.enrol(&assistant()).await.status().await;
    assert!(assistant.assistant_apps.is_empty());
    let seen = owner.status().await.assistant_apps;
    let seen: Vec<_> = seen
        .iter()
        .map(|app| (app.app_id.as_str(), app.max_duration_s))
        .collect();
    assert_eq!(seen, [(TASKS, 720 * HOUR)]);
    let forbidden = DenyCode::DENY_CODE_ROLE_FORBIDDEN;
    assert_eq!(guest.refused(ListClients::default()).await, forbidden);
    assert_eq!(guest.refused(ListHistory::default()).await, forbidden);
    let Response::Clients(list) = owner.ask(ListClients::default()).await else {
        panic!("no list");
    };
    let names: Vec<&str> = list.clients.iter().map(|client| &*client.name).collect();
    assert_eq!(names, ["phone", "viewer", "assistant"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_is_read_page_by_page() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    for _ in 0..3 {
        owner.approve(&phone(), phone().open(HOUR)).await;
    }
    let mut before_sequence = 0;
    let mut sequences = Vec::new();
    loop {
        let request = ListHistory {
            before_sequence,
            page_size: 3,
            ..ListHistory::default()
        };
        let Response::History(page) = owner.ask(request).await else {
            panic!("no page");
        };
        sequences.extend(page.entries.iter().map(|entry| entry.sequence));
        before_sequence = page.next_before_sequence;
        if before_sequence == 0 {
            let first = page.entries.last().expect("entry");
            assert_eq!(first.action, AuditAction::AUDIT_ACTION_ENROL);
            assert_eq!(first.client_name, "phone");
            break;
        }
    }
    let newest = sequences[0];
    assert!(newest >= 4);
    assert_eq!(sequences, (1..=newest).rev().collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_state_names_a_wrong_date_and_the_time_of_the_node() {
    let node = TestNode::start().await;
    let day = Duration::from_hours(24);
    let now = SystemTime::UNIX_EPOCH + day * 21_000;
    node.clock.set_wall_time(now);
    let mut owner = node.enrol(&phone()).await;
    let status = owner.status().await;
    assert_eq!(status.at_unix_ms, 21_000 * 86_400_000);
    assert_eq!(status.clock_fault, ClockFault::CLOCK_FAULT_UNSPECIFIED);
    node.clock.set_wall_time(now - day);
    let status = owner.status().await;
    assert_eq!(status.clock_fault, ClockFault::CLOCK_FAULT_WALL_TIME);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_history_names_the_client_an_owner_acted_for() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&viewer()).await;
    owner.approve(&phone(), viewer().open(HOUR)).await;
    let Response::History(page) = owner.ask(ListHistory::default()).await else {
        panic!("no page");
    };
    let opened = page
        .entries
        .iter()
        .find(|entry| entry.action == AuditAction::AUDIT_ACTION_OPEN_GRANT)
        .expect("entry");
    assert_eq!(opened.client_id, phone().id().to_string());
    assert_eq!(opened.target_client_id, viewer().id().to_string());
}

async fn get(address: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(address).await.expect("connected");
    let request = format!("GET {path} HTTP/1.1\r\nHost: guard\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.expect("read");
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn readiness_and_metrics_follow_the_state() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let address = free.local_addr().expect("address");
    drop(free);
    let node = TestNode::start_with_metrics(address).await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    node.access.enforce();
    assert!(get(address, "/readyz").await.starts_with("HTTP/1.1 200"));
    let metrics = get(address, "/metrics").await;
    for line in ["hub_guard_open_grants 1", "hub_guard_clients 1"] {
        assert!(metrics.contains(line), "{metrics}");
    }
    assert!(!metrics.contains("phone") && !metrics.contains(phone().id().as_str()));
    node.break_log();
    node.enrol_is_refused(&laptop()).await;
    assert!(get(address, "/readyz").await.starts_with("HTTP/1.1 503"));
    assert!(get(address, "/healthz").await.starts_with("HTTP/1.1 200"));
}
