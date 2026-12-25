mod support;

use std::sync::Arc;
use std::time::Duration;

use hub_protocol::tunnel::ErrorCode;
use hub_relay::relay::RelayLimits;
use hub_testing::signal;
use hub_transport::channel::ChannelAcceptor;
use hub_transport::channel::ChannelError;
use hub_transport::tls::AnyKey;
use hub_transport::tunnel::TunnelStatus;
use hub_transport::{TransportError, Tunnel as _};
use support::{PATIENCE, echo, identity, node_id, serve_echo, start, start_at, wait_for};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::time::Instant;

#[tokio::test]
async fn a_client_reaches_its_node_and_large_data_arrives_unchanged() {
    let relay = start(RelayLimits::default()).await;
    let _first = relay.echo_node(1).await;
    let _second = relay.echo_node(2).await;
    let payload: Vec<u8> = (0..1_000_000_u32).map(|value| value as u8).collect();
    for seed in [1, 2] {
        let channel = relay.connect(seed).await;
        let (mut reader, mut writer) = tokio::io::split(channel);
        let sent = payload.clone();
        let sending = tokio::spawn(async move {
            writer.write_all(&sent).await.expect("write");
            writer.shutdown().await.expect("shutdown");
        });
        let mut received = Vec::new();
        let reading = reader.read_to_end(&mut received);
        let ended = tokio::time::timeout(PATIENCE, reading).await;
        ended.expect("in time").expect("a clean end");
        sending.await.expect("sender");
        assert!(received == payload, "{} bytes", received.len());
    }
}

#[tokio::test]
async fn an_offline_node_is_reported_after_the_hold_time() {
    let relay = start(RelayLimits::default()).await;
    let error = relay
        .connector(1, Duration::from_secs(1))
        .connect()
        .await
        .expect_err("offline");
    assert_eq!(error, ChannelError::Transport(TransportError::NodeOffline));
}

#[tokio::test]
async fn a_restart_of_the_relay_heals_without_a_new_join() {
    let relay = start(RelayLimits::default()).await;
    let tunnel = relay.echo_node(1).await;
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"before").await.expect("echo");

    relay.relay.shutdown(Duration::ZERO).await;
    assert!(echo(&mut channel, b"cut").await.is_err());
    let started = Instant::now();
    let connector = relay.connector(1, PATIENCE);
    let reconnecting = tokio::spawn(async move { connector.connect().await });
    let store = relay.store.clone();
    let (nodes, clients) = (relay.nodes, relay.clients);
    drop(relay);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _relay = start_at(RelayLimits::default(), store, nodes, clients).await;
    let mut channel = reconnecting.await.expect("task").expect("channel");
    echo(&mut channel, b"after").await.expect("echo");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(*tunnel.status().borrow(), TunnelStatus::Online);
}

#[tokio::test]
async fn a_drain_lets_open_streams_finish() {
    let relay = start(RelayLimits::default()).await;
    let _tunnel = relay.echo_node(1).await;
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"before").await.expect("echo");
    let router = relay.relay.router().clone();
    let draining = tokio::spawn(async move { relay.relay.shutdown(PATIENCE).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    echo(&mut channel, b"during").await.expect("echo");
    assert_eq!(router.active_streams(), 1);
    let started = Instant::now();
    drop(channel);
    draining.await.expect("drain");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_draining_guard_keeps_streams_and_leaves_the_relay() {
    let relay = start(RelayLimits::default()).await;
    let tunnel = relay.echo_node(1).await;
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"before").await.expect("echo");
    let leaving = tunnel.clone();
    let draining = tokio::spawn(async move { leaving.drain(PATIENCE).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    echo(&mut channel, b"during").await.expect("echo");
    assert_eq!(relay.relay.router().online(), 0);
    drop(channel);
    tokio::time::timeout(Duration::from_secs(5), draining)
        .await
        .expect("in time")
        .expect("drain");
    assert_eq!(tunnel.accept().await.err(), Some(TransportError::Closed));
}

#[tokio::test]
async fn a_signal_is_acknowledged_only_after_delivery() {
    let relay = start(RelayLimits::default()).await;
    let tunnel = relay.joined(1).await;
    tunnel.send_signal(signal(&node_id(1))).await.expect("ack");
    assert_eq!(relay.signals.0.delivered(), vec![signal(&node_id(1))]);
    relay.signals.0.refuse(true);
    let waiting = tunnel.send_signal(signal(&node_id(1)));
    assert!(
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .is_err()
    );
    relay.signals.0.refuse(false);
    let foreign = tunnel.send_signal(signal(&node_id(2)));
    assert!(
        tokio::time::timeout(Duration::from_secs(1), foreign)
            .await
            .is_err()
    );
    assert_eq!(relay.signals.0.delivered().len(), 1);
}

#[tokio::test]
async fn a_stream_that_the_node_ended_gives_its_place_back() {
    let relay = start(RelayLimits::default()).await;
    let tunnel = relay.joined(1).await;
    let acceptor = ChannelAcceptor::new(&identity(1), Arc::new(AnyKey)).expect("acceptor");
    let ending = tokio::spawn(async move {
        let stream = tunnel.accept().await.expect("stream");
        let mut secured = acceptor.accept(stream).await.expect("channel");
        secured.shutdown().await.expect("shutdown");
        drop(secured);
        tunnel
    });
    let kept = relay.connect(1).await;
    let _tunnel = ending.await.expect("node");
    let router = relay.relay.router().clone();
    let freed = async {
        while router.active_streams() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, freed)
        .await
        .expect("a free place");
    drop(kept);
}

#[tokio::test]
async fn a_removed_node_loses_its_tunnel() {
    let relay = start(RelayLimits::default()).await;
    let tunnel = relay.echo_node(1).await;
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"before").await.expect("echo");
    assert!(relay.store.remove(&node_id(1)).await.expect("remove"));
    let refused = TunnelStatus::Refused(ErrorCode::ERROR_CODE_JOIN_REQUIRED);
    wait_for(&tunnel, refused).await;
    assert!(echo(&mut channel, b"after").await.is_err());
}

#[tokio::test]
async fn a_second_tunnel_with_the_same_key_replaces_the_first_and_is_counted() {
    let relay = start(RelayLimits::default()).await;
    let first = relay.joined(1).await;
    let second = Arc::new(relay.tunnel(1, None));
    wait_for(&second, TunnelStatus::Online).await;
    let replaced = TunnelStatus::Refused(ErrorCode::ERROR_CODE_REPLACED);
    wait_for(&first, replaced).await;
    assert_eq!(relay.metrics.replacements(), 1);
    assert_eq!(relay.relay.router().online(), 1);
    serve_echo(second, 1);
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"second").await.expect("echo");
}

#[tokio::test]
async fn stream_limits_hold_per_node_and_in_total() {
    let relay = start(RelayLimits {
        streams: 3,
        streams_per_node: 2,
        ..RelayLimits::default()
    })
    .await;
    let _first = relay.echo_node(1).await;
    let _second = relay.echo_node(2).await;
    let hold = Duration::from_millis(500);
    let one = relay.connect(1).await;
    let _two = relay.connect(1).await;
    assert!(relay.connector(1, hold).connect().await.is_err());
    let _three = relay.connect(2).await;
    assert!(relay.connector(2, hold).connect().await.is_err());
    drop(one);
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"free again").await.expect("echo");
}
