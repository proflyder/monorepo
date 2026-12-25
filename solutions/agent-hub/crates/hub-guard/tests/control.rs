#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::time::Duration;

use hub_guard::config::{ConfigSource as _, LiveConfig};
use hub_guard::control::{Command, ControlClient, ControlServer, Reply};
use hub_guard::service::StartError;
use hub_protocol::channel::{DenyCode, Lock};
use tokio::io::AsyncWriteExt as _;
use tokio::net::UnixStream;

use support::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_outlives_a_restart_and_only_the_node_undoes_it() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    let envelope = phone().sign(&owner.challenge(phone().open(HOUR)).await);
    owner.ask(Lock::default()).await;
    assert!(node.access.open_grants().is_empty());
    assert_eq!(
        owner.refused(envelope).await,
        DenyCode::DENY_CODE_CHALLENGE_INVALID
    );
    let locked = DenyCode::DENY_CODE_LOCKED;

    let node = node.restart().await.expect("restarted");
    let mut owner = node.connect(phone().seed, 1).await;
    assert!(owner.status().await.locked);
    assert_eq!(owner.refused(phone().open(HOUR)).await, locked);
    assert_eq!(node.command(Command::Unlock).await, Reply::Done);
    owner.approve(&phone(), phone().open(HOUR)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_lock_is_written_once_per_change() {
    let node = TestNode::start().await;
    let mut guest = node.enrol(&viewer()).await;
    let written = || node.log().matches("AUDIT_ACTION_LOCK").count();
    for _ in 0..3000 {
        node.clock.advance(Duration::from_millis(50));
        guest.ask(Lock::default()).await;
    }
    assert!(node.access.is_locked());
    assert!((1..=4).contains(&written()), "{}", written());
    let before = written();
    node.command(Command::Unlock).await;
    guest.ask(Lock::default()).await;
    assert!(node.access.is_locked());
    assert_eq!(written(), before + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_metrics_address_is_loopback() {
    for (address, accepted) in [
        ("127.0.0.1:0", true),
        ("[::1]:0", true),
        ("0.0.0.0:0", false),
        ("[::]:0", false),
        ("192.0.2.1:9100", false),
    ] {
        let node = TestNode::start().await;
        let address = address.parse().expect("address");
        let started = node.restart_with(Some(address)).await;
        let refused =
            matches!(started.err(), Some(StartError::MetricsAddress(it)) if it == address);
        assert_eq!(refused, !accepted, "{address}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_administrator_sees_and_ends_access() {
    let node = TestNode::start().await;
    let mut owner = node.enrol(&phone()).await;
    node.enrol(&viewer()).await;
    owner.approve(&phone(), phone().open(HOUR)).await;
    owner.approve(&phone(), viewer().open(HOUR)).await;
    let Reply::Status(status) = node.command(Command::Status).await else {
        panic!("no status");
    };
    assert_eq!((status.clients, status.open_grants), (2, 2));
    assert!(status.ready && !status.locked);
    let close = Command::CloseGrant {
        client: phone().id().to_string(),
        app: APP.to_owned(),
    };
    for was_open in [true, false] {
        assert_eq!(
            node.command(close.clone()).await,
            Reply::Closed { was_open }
        );
    }
    let unknown = laptop().id().to_string();
    node.refused_command(Command::Revoke { client: unknown })
        .await;
    assert_eq!(
        node.command(Command::RevokeAll).await,
        Reply::Revoked { clients: 2 }
    );
    assert!(owner.is_closed().await);
    assert!(node.access.open_grants().is_empty());
    let node = node.restart().await.expect("restarted");
    assert_eq!(node.command(Command::Clients).await, Reply::Clients(vec![]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_account_or_a_broken_line_gets_no_answer() {
    let node = TestNode::start().await;
    let socket = control_socket(node.directory.path());
    let mode = std::fs::metadata(&socket)
        .expect("socket")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    for line in ["", "x\n", "{\"status\":1}\n", "\"unlock\" \"unlock\"\n"] {
        let mut stream = UnixStream::connect(&socket).await.expect("connected");
        stream.write_all(line.as_bytes()).await.expect("write");
        stream.shutdown().await.expect("shutdown");
        let mut answer = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut stream, &mut answer)
            .await
            .expect("read");
        assert_eq!(answer, "", "{line}");
    }

    let other = node.directory.path().join("other.sock");
    let server = ControlServer {
        access: node.access.clone(),
        config: Arc::new(LiveConfig::new(node.config.read().expect("configuration"))),
        administrator: node.uid + 1,
    };
    let running = tokio::spawn(server.run(ControlServer::bind(&other).expect("socket")));
    let mut client = ControlClient::connect(&other).await.expect("connected");
    assert!(client.call(&Command::Lock).await.is_err());
    assert!(!node.access.is_locked());
    running.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_log_stops_the_next_start() {
    let node = TestNode::start().await;
    node.enrol(&phone()).await;
    let edited = node.log().replace("\"phone\"", "\"other\"");
    std::fs::write(node.log_file(), edited).expect("log");
    let refused = node.restart().await.err().expect("refused");
    assert!(matches!(refused, StartError::Audit(_)), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_state_directory_serves_one_guard() {
    let node = TestNode::start().await;
    let settings = hub_guard::service::Settings {
        state: node.directory.path().to_owned(),
        control_socket: control_socket(node.directory.path()),
        adapters: node.directory.path().to_owned(),
        administrator: node.uid,
        metrics_listen: None,
    };
    let system = hub_guard::service::System {
        clock: node.clock.clone(),
        entropy: Arc::new(hub_identity::entropy::SystemEntropy),
        attestation: Arc::new(FakeAttestation),
        config: Arc::new(node.config),
    };
    let refused = hub_guard::service::Guard::open(settings, system)
        .err()
        .expect("refused");
    assert!(matches!(refused, StartError::Running), "{refused}");
}
