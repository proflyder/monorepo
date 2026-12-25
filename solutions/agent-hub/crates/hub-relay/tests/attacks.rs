mod support;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use buffa::MessageField;
use hub_identity::join::prove;
use hub_identity::signer::Signer as _;
use hub_protocol::contract::TUNNEL_VERSIONS;
use hub_protocol::tunnel::node_frame::Body as NodeBody;
use hub_protocol::tunnel::relay_frame::Body as RelayBody;
use hub_protocol::tunnel::{ErrorCode, NodeFrame, NodeHello, RelayFrame};
use hub_relay::gate::GateLimits;
use hub_relay::relay::RelayLimits;
use hub_relay::store::TOKEN_LIFETIME;
use hub_testing::signer;
use hub_transport::framed::Framed;
use hub_transport::join_token::JoinToken;
use hub_transport::link::NodeLink;
use hub_transport::tls::{PinnedKey, TUNNEL, TlsClient, TlsError};
use support::{PATIENCE, TUNNEL_SEEDS, TestRelay, echo, identity, node_id, relay_key, start};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout};

struct Claim<'a> {
    node: u8,
    signed_by: u8,
    tunnel: u8,
    token: Option<&'a JoinToken>,
}

async fn claim(relay: &TestRelay, claim: Claim<'_>) -> Option<ErrorCode> {
    let tls = TlsClient::new(
        TUNNEL,
        &identity(claim.tunnel),
        Arc::new(PinnedKey(relay_key())),
    )
    .expect("client");
    let stream = TcpStream::connect(relay.nodes).await.expect("connect");
    let secured = tls.connect(stream).await.expect("handshake");
    let exporter = *secured.exporter();
    let (_link, control) = NodeLink::accept(secured, 8).await.expect("link");
    let mut control = Framed::new(control);
    let _hello: RelayFrame = control.read().await.expect("hello");
    let join = claim.token.map(|token| {
        prove(
            &signer(claim.signed_by),
            signer(claim.tunnel).public_key().digest(),
            token.as_bytes(),
            &exporter,
        )
        .expect("proof")
    });
    let hello = NodeHello {
        versions: MessageField::some(TUNNEL_VERSIONS.into()),
        node_id: node_id(claim.node).to_string(),
        join: join.map_or_else(MessageField::none, MessageField::some),
        ..NodeHello::default()
    };
    let frame = NodeFrame {
        body: Some(NodeBody::from(hello)),
        ..NodeFrame::default()
    };
    control.write(&frame).await.expect("write");
    match control.read::<RelayFrame>().await.expect("answer").body {
        Some(RelayBody::Ready(_)) => None,
        Some(RelayBody::Error(error)) => error.code.as_known(),
        other => panic!("unexpected answer: {other:?}"),
    }
}

const fn own(seed: u8, token: Option<&JoinToken>) -> Claim<'_> {
    Claim {
        node: seed,
        signed_by: seed,
        tunnel: seed + TUNNEL_SEEDS,
        token,
    }
}

#[tokio::test]
async fn a_token_works_once_in_time_and_only_if_it_was_issued() {
    let relay = start(RelayLimits::default()).await;
    let refused = Some(ErrorCode::ERROR_CODE_JOIN_REFUSED);
    assert_eq!(
        claim(&relay, own(1, None)).await,
        Some(ErrorCode::ERROR_CODE_JOIN_REQUIRED)
    );
    assert_eq!(
        claim(&relay, own(1, Some(&JoinToken::generate()))).await,
        refused
    );
    let expired = relay.token_from(SystemTime::now() - TOKEN_LIFETIME).await;
    assert_eq!(claim(&relay, own(1, Some(&expired))).await, refused);
    let token = relay.token().await;
    assert_eq!(claim(&relay, own(1, Some(&token))).await, None);
    assert_eq!(claim(&relay, own(2, Some(&token))).await, refused);
    assert_eq!(claim(&relay, own(1, None)).await, None);
}

#[tokio::test]
async fn a_node_cannot_take_the_identifier_of_another() {
    let relay = start(RelayLimits::default()).await;
    let _victim = relay.echo_node(1).await;
    let token = relay.token().await;
    let foreign = |token| Claim {
        node: 1,
        signed_by: 2,
        tunnel: 2 + TUNNEL_SEEDS,
        token,
    };
    assert_eq!(
        claim(&relay, foreign(Some(&token))).await,
        Some(ErrorCode::ERROR_CODE_NODE_ID_MISMATCH)
    );
    assert_eq!(
        claim(&relay, foreign(None)).await,
        Some(ErrorCode::ERROR_CODE_JOIN_REQUIRED)
    );
    assert_eq!(relay.metrics.replacements(), 0);
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"still the victim").await.expect("echo");
}

#[tokio::test]
async fn an_address_that_fails_often_is_blocked_while_tunnels_stay() {
    let relay = start(RelayLimits::default()).await;
    let _tunnel = relay.echo_node(1).await;
    for _ in 0..5 {
        let mut stream = TcpStream::connect(relay.nodes).await.expect("connect");
        stream.write_all(b"not tls").await.expect("write");
        assert!(closes(&mut stream).await);
    }
    let tls = TlsClient::new(TUNNEL, &identity(9), Arc::new(PinnedKey(relay_key())));
    let stream = TcpStream::connect(relay.nodes).await.expect("connect");
    let blocked = tls.expect("client").connect(stream).await;
    assert_eq!(blocked.err(), Some(TlsError::Closed));
    let mut channel = relay.connect(1).await;
    echo(&mut channel, b"unaffected").await.expect("echo");
}

async fn closes(stream: &mut TcpStream) -> bool {
    let mut rest = Vec::new();
    timeout(PATIENCE, stream.read_to_end(&mut rest))
        .await
        .is_ok()
}

#[tokio::test]
async fn half_open_floods_leave_sessions_alone_and_free_their_places() {
    let limits = GateLimits {
        pending: 8,
        pending_per_address: 4,
        failures_per_minute: None,
    };
    let relay = start(RelayLimits {
        tunnels: limits,
        clients: limits,
        ..RelayLimits::default()
    })
    .await;
    let _tunnel = relay.echo_node(1).await;
    let mut channel = relay.connect(1).await;
    let mut flood = Vec::new();
    for _ in 0..50 {
        flood.push(TcpStream::connect(relay.nodes).await.expect("connect"));
        flood.push(TcpStream::connect(relay.clients).await.expect("connect"));
    }
    let quick = echo(&mut channel, b"during the flood").await.expect("echo");
    assert!(quick < Duration::from_secs(1));
    let text = relay.metrics.render(1, 1).expect("metrics");
    for port in ["node", "client"] {
        let line = format!("connections_refused_total{{port=\"{port}\",reason=\"address_full\"}}");
        assert!(text.contains(&line), "{text}");
    }
    let started = Instant::now();
    for stream in &mut flood {
        assert!(closes(stream).await);
    }
    assert!(started.elapsed() < Duration::from_secs(8));
    let mut later = relay.connect(1).await;
    echo(&mut later, b"after the flood").await.expect("echo");
}

#[tokio::test]
async fn an_oversized_or_foreign_hello_is_cut_off() {
    let relay = start(RelayLimits::default()).await;
    let _tunnel = relay.echo_node(1).await;
    let record = [&[22, 3, 1, 64, 0, 1, 0, 255, 255][..], &[0; 20_000]].concat();
    for bytes in [&record[..], b"GET / HTTP/1.1\r\n\r\n"] {
        let mut stream = TcpStream::connect(relay.clients).await.expect("connect");
        let _cut = stream.write_all(bytes).await;
        assert!(closes(&mut stream).await);
    }
    assert_eq!(relay.relay.router().active_streams(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clients_that_stop_reading_do_not_slow_others() {
    let relay = start(RelayLimits::default()).await;
    let _tunnel = relay.echo_node(1).await;
    let mut stalled = Vec::new();
    for _ in 0..32 {
        let mut channel = relay.connect(1).await;
        let filling = async {
            let block = [1; 16 * 1024];
            while channel.write_all(&block).await.is_ok() {}
        };
        let _full = timeout(Duration::from_millis(50), filling).await;
        stalled.push(channel);
    }
    let mut channel = relay.connect(1).await;
    let mut slowest = Duration::ZERO;
    for _ in 0..100 {
        slowest = slowest.max(echo(&mut channel, &[2; 64]).await.expect("echo"));
    }
    println!("slowest round trip next to 32 stalled streams: {slowest:?}");
    assert!(slowest < Duration::from_secs(1));
}
