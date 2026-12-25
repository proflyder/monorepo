use std::time::Duration;

use hub_transport::link::{LinkClosed, LinkStream, NodeLink, RelayLink};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, duplex};
use tokio::time::timeout;

const BUFFER: usize = 1024 * 1024;

async fn linked(max_streams: u32) -> (RelayLink, NodeLink, [LinkStream; 2]) {
    let (near, far) = duplex(BUFFER);
    let (relay, node) = tokio::join!(RelayLink::open(near), NodeLink::accept(far, max_streams));
    let ((relay, relay_control), (node, node_control)) =
        (relay.expect("relay"), node.expect("node"));
    (relay, node, [relay_control, node_control])
}

async fn stream(relay: &RelayLink, node: &mut NodeLink) -> (LinkStream, LinkStream) {
    let (near, far) = tokio::join!(relay.stream(), node.stream());
    (near.expect("near"), far.expect("far"))
}

#[tokio::test]
async fn data_and_the_end_of_a_stream_arrive_in_order() {
    let (relay, mut node, _control) = linked(8).await;
    let (mut near, mut far) = stream(&relay, &mut node).await;
    let payload: Vec<u8> = (0..500_000_u32).map(|value| value as u8).collect();
    let sent = payload.clone();
    let writing = tokio::spawn(async move {
        near.write_all(&sent).await.expect("write");
        near.shutdown().await.expect("shutdown");
        let mut answer = Vec::new();
        near.read_to_end(&mut answer).await.expect("answer");
        answer
    });
    let mut received = Vec::new();
    far.read_to_end(&mut received).await.expect("read");
    assert!(received == payload);
    far.write_all(b"after the half close").await.expect("write");
    far.shutdown().await.expect("shutdown");
    assert_eq!(writing.await.expect("task"), b"after the half close");
}

#[tokio::test]
async fn a_writer_waits_for_the_reader_without_stopping_other_streams() {
    let (relay, mut node, _control) = linked(8).await;
    let (mut stalled, _unread) = stream(&relay, &mut node).await;
    let mut written = 0;
    let filling = async {
        loop {
            written += stalled.write(&[0; 16 * 1024]).await.expect("write");
        }
    };
    assert!(timeout(Duration::from_millis(200), filling).await.is_err());
    assert!(written <= 512 * 1024, "{written} bytes were buffered");
    let (mut near, mut far) = stream(&relay, &mut node).await;
    near.write_all(b"ping").await.expect("write");
    let mut received = [0; 4];
    far.read_exact(&mut received).await.expect("read");
    assert_eq!(&received, b"ping");
}

#[tokio::test]
async fn a_dropped_stream_is_an_error_for_the_other_side() {
    let (relay, mut node, _control) = linked(8).await;
    let (near, mut far) = stream(&relay, &mut node).await;
    drop(near);
    assert!(far.read_u8().await.is_err());
}

#[tokio::test]
async fn a_lost_link_ends_streams_on_both_sides() {
    let (relay, mut node, _control) = linked(8).await;
    let (mut near, mut far) = stream(&relay, &mut node).await;
    drop(relay);
    assert!(near.read_u8().await.is_err());
    assert!(far.read_u8().await.is_err());
    assert_eq!(node.stream().await.err(), Some(LinkClosed));
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_is_noticed_within_eight_seconds() {
    let (near, far) = duplex(BUFFER);
    let (mut wire, far_wire): (DuplexStream, DuplexStream) = duplex(BUFFER);
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let mut far = far;
        tokio::select! {
            _ = tokio::io::copy_bidirectional(&mut far, &mut wire) => {}
            _ = &mut stopped => std::future::pending::<()>().await,
        }
    });
    let (relay, node) = tokio::join!(RelayLink::open(near), NodeLink::accept(far_wire, 8));
    let ((relay, _control), (mut node, _node_control)) =
        (relay.expect("relay"), node.expect("node"));
    let started = tokio::time::Instant::now();
    stop.send(()).expect("running");
    relay.closed().await;
    assert!(started.elapsed() <= Duration::from_secs(8));
    assert!(node.stream().await.is_err());
    assert!(started.elapsed() <= Duration::from_secs(9));
}
