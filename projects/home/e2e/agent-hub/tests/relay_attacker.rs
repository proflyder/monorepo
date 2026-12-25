use std::sync::Arc;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{
    APP, Device, client_frame, denial, echo, ends, laptop, open_app, phone,
};
use agent_hub_e2e::hostile::{Attack, Direction, HostileRelay};
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::{RelayProcess, relay_key};
use agent_hub_e2e::{CANARY, HOUR, PATIENCE, contains, eventually, in_time, usage};
use hub_guard::platform::SystemClock;
use hub_identity::join::prove;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::DenyCode;
use hub_protocol::contract::{CHANNEL_ALPN, TUNNEL_VERSIONS};
use hub_protocol::key::NodeId;
use hub_protocol::tunnel::{ErrorCode, NodeFrame, NodeHello, RelayFrame, node_frame, relay_frame};
use hub_testing::signer;
use hub_transport::framed::Framed;
use hub_transport::join_token::JoinToken;
use hub_transport::link::NodeLink;
use hub_transport::tls::{CHANNEL, PinnedKey, Secured, TUNNEL, TlsClient, TlsError, TlsIdentity};
use rustls::version::{TLS12, TLS13};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const LAST: usize = usize::MAX;

async fn victim(relay: &HostileRelay) -> TestNode {
    let app = RecordingApp::start(Manner::Echo).await;
    let node = relay.node(app, NodeClock::System(SystemClock)).await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    node
}

async fn write(stream: &mut Secured<TcpStream>, bytes: &[u8]) -> std::io::Result<()> {
    stream.write_all(bytes).await?;
    stream.flush().await
}

fn attacks() -> Vec<Attack> {
    let flips = [3, 4, 5, 12, 30, LAST];
    let mut attacks: Vec<_> = flips
        .into_iter()
        .map(|position| Attack::Flip { position })
        .collect();
    attacks.extend([
        Attack::Drop,
        Attack::Duplicate,
        Attack::Swap,
        Attack::Insert(vec![
            23, 3, 3, 0, 20, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9,
        ]),
        Attack::Shorten,
        Attack::Cut,
    ]);
    attacks
}

#[tokio::test(flavor = "multi_thread")]
async fn altered_records_never_become_other_bytes() {
    let relay = HostileRelay::start().await;
    let node = victim(&relay).await;
    let second = vec![b'2'; 2000];
    for direction in [Direction::ToNode, Direction::ToClient] {
        for attack in attacks() {
            let name = format!("{direction:?} {attack:?}");
            let mut stream = node.dial(&phone()).await.open(APP).await;
            echo(&mut stream, b"before").await;
            let known = node.app.seen().received.len();
            relay.arm(direction, attack);
            let _cut = write(&mut stream, CANARY).await;
            eventually("the relay strikes", PATIENCE, async || !relay.is_armed()).await;
            let _cut = write(&mut stream, &second).await;
            let sent = [CANARY, &second].concat();
            let mut answer = Vec::new();
            let end = in_time(&name, stream.read_to_end(&mut answer)).await;
            assert!(end.is_err(), "{name}: the client sees a clean end");
            assert!(
                answer.len() < sent.len() && sent.starts_with(&answer),
                "{name}"
            );
            let seen = node.app.until(&name, |seen| seen.open == 0).await;
            assert!(sent.starts_with(&seen.received[known..]), "{name}");
        }
    }
    let captured = [Direction::ToNode, Direction::ToClient].map(|way| relay.captured(way).concat());
    assert!(contains(&captured[0], node.id().server_name().as_bytes()));
    for bytes in &captured {
        assert!(!contains(bytes, CANARY) && !contains(bytes, b"before"));
        assert!(!contains(bytes, phone().id().as_str().as_bytes()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_session_is_worth_nothing_later() {
    let relay = HostileRelay::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = relay.node(app, NodeClock::manual()).await;
    let mut recordings = Vec::new();
    let mut owner = node.enrol(&phone()).await;
    recordings.push(relay.captured(Direction::ToNode));
    relay.forget();
    owner.approve(&phone(), phone().opening(HOUR)).await;
    relay.forget();
    let mut stream = node.dial(&phone()).await.open(APP).await;
    echo(&mut stream, CANARY).await;
    recordings.push(relay.captured(Direction::ToNode));
    let before = node.app.seen();
    let audit = node.audit();
    for recording in recordings {
        assert!(recording.len() > 2);
        let mut replay = relay.stream(&node).await;
        for record in recording {
            let _refused = replay.write_all(&record).await;
        }
        let _refused = replay.flush().await;
        let _end = ends(&mut replay).await;
    }
    let after = node.app.seen();
    assert_eq!(after.connections, before.connections);
    assert_eq!(after.received, before.received);
    assert_eq!(node.clients().await, [phone().id().to_string()]);
    assert_eq!(node.audit(), audit);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_led_to_another_node_notices() {
    let relay = HostileRelay::start().await;
    let (wanted, other) = tokio::join!(victim(&relay), victim(&relay));
    relay.detour(&wanted, &other);
    let stream = TcpStream::connect(relay.addresses.clients)
        .await
        .expect("relay");
    let led_away = phone().secure(stream, wanted.key).await;
    assert_eq!(led_away.err(), Some(TlsError::PeerRefused));
    other.app.assert_untouched();
    wanted.app.assert_untouched();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_cannot_enrol_itself_or_borrow_a_client() {
    let relay = HostileRelay::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = relay.node(app, NodeClock::manual()).await;
    let intruder = Device {
        seed: 66,
        ..laptop()
    };
    let intrude = async |device: &Device| {
        let stream = relay.stream(&node).await;
        device.secure(stream, node.key).await.expect("handshake")
    };
    let guess = async |secret: &[u8]| {
        let mut channel = intrude(&intruder).await;
        channel.prepare(&intruder).await;
        channel.refused(intruder.enrol_request(secret)).await
    };
    let refused = DenyCode::DENY_CODE_ENROLMENT_REFUSED;
    assert_eq!(guess(&[0; 16]).await, refused);

    let (mut control, invite) = node.invite(&phone()).await;
    for secret in 1..=6 {
        assert_eq!(guess(&[secret; 16]).await, refused);
    }
    let mut channel = node.dial(&phone()).await;
    channel.prepare(&phone()).await;
    channel.send(phone().enrol_request(&invite.secret)).await;
    control.receive().await.expect("candidate");
    assert_eq!(guess(&invite.secret).await, refused);
    let confirm = hub_guard::control::Command::Confirm;
    control.call(&confirm).await.expect("confirmed");
    channel.receive().await;
    assert_eq!(node.clients().await, [phone().id().to_string()]);

    channel.approve(&phone(), phone().opening(HOUR)).await;
    let code = intrude(&intruder).await.refused(open_app(APP)).await;
    assert_eq!(code, DenyCode::DENY_CODE_NOT_ENROLLED);
    node.app.assert_untouched();
}

fn foreign_client(version: &'static rustls::SupportedProtocolVersion) -> TlsConnector {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[version])
        .expect("versions")
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    config.alpn_protocols = vec![CHANNEL_ALPN.into()];
    Arc::new(config).into()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_accepts_no_weaker_protocol() {
    let relay = HostileRelay::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = relay.node(app, NodeClock::manual()).await;
    let name = node.id().server_name();
    let name = rustls::pki_types::ServerName::try_from(name).expect("name");
    let attempt = async |version| {
        let stream = relay.stream(&node).await;
        let connecting = foreign_client(version).connect(name.clone(), stream);
        let error = in_time("an end", connecting).await.expect_err("refused");
        error.downcast::<rustls::Error>().ok()
    };
    let hears_the_guard =
        |error: &Option<rustls::Error>| matches!(error, Some(rustls::Error::InvalidCertificate(_)));
    assert!(hears_the_guard(&attempt(&TLS13).await));
    assert!(!hears_the_guard(&attempt(&TLS12).await));

    let identity = TlsIdentity::new(Arc::new(signer(phone().seed))).expect("identity");
    let tls = TlsClient::new(TUNNEL, &identity, Arc::new(PinnedKey(node.key))).expect("client");
    let stream = relay.stream(&node).await;
    let mixed = in_time("a refusal", tls.connect_to(&node.id(), stream)).await;
    assert!(mixed.is_err());

    let frame = hub_protocol::frame::encode(&client_frame(open_app(APP))).expect("frame");
    for plain in [&b"GET / HTTP/1.1\r\nhost: app\r\n\r\n"[..], &frame] {
        let mut stream = relay.stream(&node).await;
        stream.write_all(plain).await.expect("write");
        stream.flush().await.expect("flush");
        let answer = ends(&mut stream).await.unwrap_or_default();
        assert!(answer.len() < 16);
    }
    node.app.assert_untouched();
}

fn old_server_hello() -> Vec<u8> {
    let mut body = vec![3, 3];
    body.extend([7; 32]);
    body.extend([0, 0xc0, 0x2b, 0]);
    let mut hello = vec![22, 3, 3, 0, 4 + 38, 2, 0, 0, 38];
    hello.extend(body);
    hello
}

#[tokio::test]
async fn a_client_accepts_no_weaker_protocol() {
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let node = signer(9).public_key().digest();
    let relay = async {
        let mut hello = vec![0; 5];
        far.read_exact(&mut hello).await.expect("a hello");
        far.write_all(&old_server_hello()).await.expect("write");
        far.read_to_end(&mut hello).await.expect("the end");
    };
    let device = phone();
    let connecting = async { device.secure(near, node).await.err() };
    let (error, ()) = tokio::join!(connecting, relay);
    assert_eq!(error, Some(TlsError::Handshake));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_hello_ends_the_handshake() {
    const FIRST_FREE_BYTE: usize = 11;
    let relay = HostileRelay::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = relay.node(app, NodeClock::manual()).await;
    for position in (FIRST_FREE_BYTE..220).step_by(19) {
        relay.change_hello(position);
        let stream = TcpStream::connect(relay.addresses.clients).await;
        let changed = phone().secure(stream.expect("relay"), node.key).await;
        assert!(changed.is_err(), "{position}");
    }
    relay.keep_hello();
    let mut channel = node.dial(&phone()).await;
    let code = denial(&channel.ask(open_app(APP)).await);
    assert_eq!(code, DenyCode::DENY_CODE_NOT_ENROLLED);
}

async fn claim(
    relay: &RelayProcess,
    node: &NodeId,
    signed_by: u8,
    token: Option<&JoinToken>,
) -> Option<ErrorCode> {
    const TUNNEL_SEED: u8 = 90;
    let identity = TlsIdentity::new(Arc::new(signer(TUNNEL_SEED))).expect("identity");
    let pin = Arc::new(PinnedKey(relay_key()));
    let tls = TlsClient::new(TUNNEL, &identity, pin).expect("client");
    let stream = TcpStream::connect(relay.ports.nodes).await.expect("relay");
    let secured = tls.connect(stream).await.expect("handshake");
    let exporter = *secured.exporter();
    let (_link, control) = NodeLink::accept(secured, 8).await.expect("link");
    let mut control = Framed::new(control);
    let _hello: RelayFrame = control.read().await.expect("hello");
    let tunnel = signer(TUNNEL_SEED).public_key().digest();
    let join = token.map(|token| {
        prove(&signer(signed_by), tunnel, token.as_bytes(), &exporter).expect("proof")
    });
    let hello = NodeHello {
        versions: hub_protocol::common::VersionRange::from(TUNNEL_VERSIONS).into(),
        node_id: node.to_string(),
        join: join.into(),
        ..NodeHello::default()
    };
    let frame = NodeFrame {
        body: Some(node_frame::Body::from(hello)),
        ..NodeFrame::default()
    };
    control.write(&frame).await.expect("write");
    match control.read::<RelayFrame>().await.expect("answer").body {
        Some(relay_frame::Body::Error(error)) => error.code.as_known(),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_false_node_takes_no_place_of_a_real_one() {
    let relay = RelayProcess::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = TestNode::join(&relay, app, NodeClock::manual()).await;
    let mut channel = node.enrol(&phone()).await;
    let token = relay.token().await;
    for (token, code) in [
        (None, ErrorCode::ERROR_CODE_JOIN_REQUIRED),
        (Some(&token), ErrorCode::ERROR_CODE_NODE_ID_MISMATCH),
        (
            Some(&JoinToken::generate()),
            ErrorCode::ERROR_CODE_NODE_ID_MISMATCH,
        ),
    ] {
        assert_eq!(claim(&relay, &node.id(), 91, token).await, Some(code));
    }
    channel.approve(&phone(), phone().opening(HOUR)).await;
    let mut stream = node.dial(&phone()).await.open(APP).await;
    echo(&mut stream, b"still the real node").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_the_relay_keeps_or_tells_holds_app_traffic() {
    let relay = RelayProcess::start().await;
    let app = RecordingApp::start(Manner::Echo).await;
    let node = TestNode::join(&relay, app, NodeClock::manual()).await;
    let mut channel = node.enrol(&phone()).await;
    channel.approve(&phone(), phone().opening(HOUR)).await;
    let mut stream: Secured<TcpStream> = node.dial(&phone()).await.open(APP).await;
    for _ in 0..50 {
        echo(&mut stream, CANARY).await;
    }
    let mut told = relay.log().into_bytes();
    told.extend(relay.stored());
    for path in ["/metrics", "/healthz", "/readyz", "/"] {
        told.extend(relay.http(path).await.into_bytes());
    }
    assert!(contains(&told, node.id().as_str().as_bytes()));
    for secret in [CANARY, APP.as_bytes(), phone().id().as_str().as_bytes()] {
        assert!(!contains(&told, secret));
    }
    let metrics = relay.http("/metrics").await;
    assert!(!metrics.contains(node.id().as_str()));
    #[cfg(target_os = "linux")]
    {
        assert!(usage::memory_holds(
            relay.id(),
            node.id().as_str().as_bytes()
        ));
        assert!(!usage::memory_holds(relay.id(), CANARY));
    }
    assert!(usage::of(relay.id()).descriptors > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_key_other_than_the_pinned_one_is_refused() {
    let relay = HostileRelay::start().await;
    let node = victim(&relay).await;
    let identity = TlsIdentity::new(Arc::new(signer(phone().seed))).expect("identity");
    let wrong = signer(90).public_key().digest();
    let tls = TlsClient::new(CHANNEL, &identity, Arc::new(PinnedKey(wrong))).expect("client");
    let stream = relay.stream(&node).await;
    let refused = in_time("a refusal", tls.connect_to(&node.id(), stream)).await;
    assert_eq!(refused.err(), Some(TlsError::PeerRefused));
}
