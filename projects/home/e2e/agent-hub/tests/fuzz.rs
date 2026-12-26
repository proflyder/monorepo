use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{
    APP, Channel, Device, client_frame, echo, open_app, phone, recorded_hello,
};
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::noise::Noise;
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{HOUR, in_time, usage};
use hub_guard::config::NodeConfig;
use hub_identity::approval::verify;
use hub_identity::join;
use hub_identity::signer::{ApprovalSigner as _, Signer as _};
use hub_protocol::adapter::{AdapterToGuard, GuardToAdapter};
use hub_protocol::channel::{
    ClientFrame, GetNodeStatus, GuardFrame, ListHistory, Lock, PrepareEnrolment, SignedEnvelope,
};
use hub_protocol::contract::GRANT_PAYLOAD_TYPE;
use hub_protocol::enrolment::Invite;
use hub_protocol::frame;
use hub_protocol::key::{AppId, NodeId, PublicKey};
use hub_protocol::statement::{GrantTerms, JoinTerms};
use hub_protocol::tunnel::{JoinProof, NodeFrame, NodeHello, RelayFrame};
use hub_relay::gate::GateLimits;
use hub_relay::metrics::Metrics;
use hub_relay::relay::{Relay, RelayLimits};
use hub_relay::store::Store;
use hub_testing::{MemorySignals, TestApproval, fixtures, signer};
use hub_transport::join_token::JoinToken;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream, UnixStream};

const SEEDS: [u64; 4] = [1, 2, 3, 4];
const PARSER_ROUNDS: usize = 20_000;
const NETWORK_ROUNDS: usize = 150;
const TUNNEL_KEY: u8 = 21;
const EXPORTER: [u8; 32] = [5; 32];

fn damaged_inputs(originals: &[Vec<u8>], mut parse: impl FnMut(&[u8])) {
    for original in originals {
        parse(original);
    }
    for seed in SEEDS {
        let mut noise = Noise::new(seed);
        for _ in 0..PARSER_ROUNDS / SEEDS.len() {
            parse(&noise.input(originals));
        }
    }
}

fn golden_frames() -> Vec<Vec<u8>> {
    let contract = fixtures::contract();
    let frames = contract["frames"].as_array().expect("frames").iter();
    let rejected = contract["rejected_frames"].as_array().expect("frames");
    frames
        .chain(rejected)
        .map(|case| hex::decode(case["frame"].as_str().expect("text")).expect("bytes"))
        .collect()
}

fn join_proof() -> JoinProof {
    let tunnel = signer(TUNNEL_KEY).public_key().digest();
    join::prove(&signer(20), tunnel, &[7; 32], &EXPORTER).expect("proof")
}

#[test]
fn frames_parse_or_are_refused() {
    damaged_inputs(&golden_frames(), |input| {
        let _ = frame::split(input);
        let _ = frame::decode::<ClientFrame>(input);
        let _ = frame::decode::<GuardFrame>(input);
        let _ = frame::decode::<NodeFrame>(input);
        let _ = frame::decode::<RelayFrame>(input);
        let _ = frame::decode::<AdapterToGuard>(input);
        let _ = frame::decode::<GuardToAdapter>(input);
    });
}

#[test]
fn a_statement_has_one_encoding() {
    let join = join_proof().statement;
    let mut accepted = 0;
    damaged_inputs(&[fixtures::statement(), join], |input| {
        if let Ok(terms) = GrantTerms::decode(input) {
            assert_eq!(terms.encode().expect("statement"), input);
            accepted += 1;
        }
        if let Ok(terms) = JoinTerms::decode(input) {
            assert_eq!(terms.encode(), input);
            accepted += 1;
        }
    });
    assert!(accepted >= 2);
}

#[test]
fn only_the_signed_statement_is_approved() {
    let issued = fixtures::statement();
    for approval in [TestApproval::ecdsa(101), TestApproval::webauthn(102)] {
        let envelope = approval.sign(GRANT_PAYLOAD_TYPE, &issued).expect("signed");
        let encoded = frame::encode(&envelope).expect("frame");
        let mut accepted = 0;
        for seed in SEEDS {
            let mut noise = Noise::new(seed);
            for _ in 0..PARSER_ROUNDS / 20 {
                let input = noise.damaged(&encoded[4..]);
                let Ok(changed) = frame::decode_body::<SignedEnvelope>(&input) else {
                    continue;
                };
                if verify(&changed, &issued, approval.key()).is_ok() {
                    assert_eq!(changed.payload, envelope.payload);
                    assert_eq!(changed.payload_type, envelope.payload_type);
                    assert_eq!(changed.signature, envelope.signature);
                    accepted += 1;
                }
            }
        }
        assert!(accepted < PARSER_ROUNDS / 20);
        assert!(verify(&envelope, &issued, approval.key()).is_ok());
    }
}

#[test]
fn a_changed_join_proof_does_not_hold() {
    let proof = join_proof();
    let tunnel = signer(TUNNEL_KEY).public_key().digest();
    assert!(join::verify(&proof, tunnel, &EXPORTER).is_ok());
    let encoded = frame::encode(&proof).expect("frame");
    for seed in SEEDS {
        let mut noise = Noise::new(seed);
        for _ in 0..PARSER_ROUNDS / 20 {
            let input = noise.damaged(&encoded[4..]);
            let Ok(changed) = frame::decode_body::<JoinProof>(&input) else {
                continue;
            };
            if join::verify(&changed, tunnel, &EXPORTER).is_ok() {
                assert_eq!(changed.token, proof.token);
                assert_eq!(changed.statement, proof.statement);
                assert_eq!(changed.node_public_key, proof.node_public_key);
            }
        }
    }
}

#[test]
fn texts_and_keys_parse_or_are_refused() {
    let invite = Invite {
        node_key: signer(1).public_key().digest(),
        relay_address: "192.0.2.10:7444".to_owned(),
        secret: [0x42; 16],
    };
    let originals = [
        invite.to_text().into_bytes(),
        JoinToken::generate().to_text().to_string().into_bytes(),
        signer(1).public_key().spki().to_vec(),
        NodeId::from(signer(1).public_key().digest())
            .server_name()
            .into_bytes(),
        b"terminal".to_vec(),
        CONFIGURATION.as_bytes().to_vec(),
    ];
    assert!(NodeConfig::parse(CONFIGURATION.as_bytes()).is_ok());
    damaged_inputs(&originals, |input| {
        let _ = PublicKey::from_spki(input);
        let text = String::from_utf8_lossy(input);
        if let Ok(invite) = Invite::parse(&text) {
            assert_eq!(Invite::parse(&invite.to_text()), Ok(invite));
        }
        let _ = JoinToken::parse(&text);
        let _ = NodeId::from_server_name(&text);
        let _ = AppId::parse(&text);
    });
    let mut noise = Noise::new(9);
    for _ in 0..PARSER_ROUNDS / 20 {
        let _ = NodeConfig::parse(&noise.damaged(CONFIGURATION.as_bytes()));
    }
}

const CONFIGURATION: &str = "
node_name: lab
relay_address: 192.0.2.10:7443
relay_key: 0101010101010101010101010101010101010101010101010101010101010101
client_relay_address: 192.0.2.10:7444
apps:
  terminal:
    connect: tcp:127.0.0.1:8080
    max_duration_s: {owner: 28800, viewer: 3600}
  tasks:
    adapter: {uid: 501, gid: 20, modes: [tasks]}
    assistant: until_revoked
";

async fn node_on(relay: &RelayProcess) -> TestNode {
    let app = RecordingApp::start(Manner::Echo).await;
    TestNode::join(relay, app, NodeClock::manual()).await
}

async fn throw(address: std::net::SocketAddr, input: &[u8]) {
    let mut stream = TcpStream::connect(address).await.expect("open port");
    let _cut = stream.write_all(input).await;
    let _cut = stream.shutdown().await;
    let mut answer = Vec::new();
    let _cut = in_time("an end", stream.read_to_end(&mut answer)).await;
    assert!(answer.len() < 16 * 1024);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_port_survives_damaged_hellos() {
    let relay = RelayProcess::start().await;
    let node = node_on(&relay).await;
    let mut owner = node.enrol(&phone()).await;
    owner.approve(&phone(), phone().opening(HOUR)).await;
    let mut stream = node.dial(&phone()).await.open(APP).await;
    let originals = [recorded_hello(&node.id()).await];
    let before = relay.usage();
    for seed in SEEDS {
        let mut noise = Noise::new(seed);
        for _ in 0..NETWORK_ROUNDS / SEEDS.len() {
            throw(relay.ports.clients, &noise.input(&originals)).await;
        }
    }
    echo(&mut stream, b"alive").await;
    echo(&mut node.dial(&phone()).await.open(APP).await, b"open").await;
    let after = usage::of(relay.id());
    assert!(after.descriptors <= before.descriptors + 8);
    assert_eq!(node.app.seen().received, b"aliveopen");
    assert!(!relay.log().contains("panicked"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_node_port_survives_damaged_hellos() {
    use agent_hub_e2e::relay::RELAY_SEED;
    use hub_identity::join::prove;
    use hub_protocol::tunnel::node_frame::Body;
    use hub_transport::framed::Framed;
    use hub_transport::link::NodeLink;
    use hub_transport::tls::{PinnedKey, TUNNEL, TlsClient, TlsIdentity};

    let store = Arc::new(Store::open_in_memory().expect("store"));
    let token = JoinToken::generate();
    let digest: [u8; 32] = {
        use sha2::Digest as _;
        sha2::Sha256::digest(token.as_bytes()).into()
    };
    let added = store.add_token(digest, SystemTime::now()).await;
    assert!(added.expect("token"));
    let limits = RelayLimits {
        tunnels: GateLimits {
            failures_per_minute: None,
            ..RelayLimits::default().tunnels
        },
        ..RelayLimits::default()
    };
    let relay = Relay::new(
        Arc::new(signer(RELAY_SEED)),
        store,
        MemorySignals::default(),
        limits,
        Arc::new(Metrics::default()),
    )
    .expect("relay");
    let nodes = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let clients = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let address = nodes.local_addr().expect("address");
    relay.start(nodes, clients);

    let identity = TlsIdentity::new(Arc::new(signer(TUNNEL_KEY))).expect("identity");
    let pin = Arc::new(PinnedKey(signer(RELAY_SEED).public_key().digest()));
    let tls = TlsClient::new(TUNNEL, &identity, pin).expect("client");
    let tunnel = signer(TUNNEL_KEY).public_key().digest();
    for seed in SEEDS {
        let mut noise = Noise::new(seed);
        for _ in 0..NETWORK_ROUNDS / SEEDS.len() {
            throw(address, &noise.bytes(400)).await;
            let stream = TcpStream::connect(address).await.expect("relay");
            let secured = in_time("a handshake", tls.connect(stream)).await;
            let secured = secured.expect("handshake");
            let exporter = *secured.exporter();
            let link = NodeLink::accept(secured, 8).await;
            let (_link, control) = link.expect("link");
            let mut control = Framed::new(control);
            let _hello: RelayFrame = control.read().await.expect("hello");
            let join = prove(&signer(20), tunnel, &[7; 32], &exporter).expect("proof");
            let hello = NodeHello {
                versions: hub_protocol::common::VersionRange::from(
                    hub_protocol::contract::TUNNEL_VERSIONS,
                )
                .into(),
                node_id: NodeId::from(signer(20).public_key().digest()).to_string(),
                join: Some(join).into(),
                ..NodeHello::default()
            };
            let frame = NodeFrame {
                body: Some(Body::from(hello)),
                ..NodeFrame::default()
            };
            let input = noise.damaged(&frame::encode(&frame).expect("frame"));
            let (mut stream, _) = control.into_parts();
            let _cut = stream.write_all(&input).await;
            let _cut = stream.shutdown().await;
            let _cut = in_time("an end", stream.read_to_end(&mut Vec::new())).await;
            assert_eq!(relay.router().online(), 0);
        }
    }
    relay.shutdown(Duration::from_secs(1)).await;
}

async fn send_noise(node: &TestNode, device: &Device, seed: u64, originals: &[Vec<u8>]) {
    let mut noise = Noise::new(seed);
    for _ in 0..NETWORK_ROUNDS {
        let mut stream = node.dial(device).await.into_stream();
        for _ in 0..3 {
            let _cut = stream.write_all(&noise.input(originals)).await;
        }
        let _cut = stream.shutdown().await;
        let _cut = in_time("an end", stream.read_to_end(&mut Vec::new())).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_guard_survives_damaged_requests() {
    let relay = RelayProcess::start().await;
    let node = node_on(&relay).await;
    node.enrol(&phone()).await;
    let stranger = Device {
        seed: 77,
        ..phone()
    };
    let mut originals: Vec<_> = [
        client_frame(open_app(APP)),
        client_frame(phone().opening(HOUR)),
        client_frame(PrepareEnrolment {
            key_commitment: vec![3; 32],
            ..PrepareEnrolment::default()
        }),
        client_frame(phone().enrol_request(&[3; 16])),
        client_frame(phone().sign(&fixtures::statement())),
        client_frame(phone().revoking()),
        client_frame(ListHistory::default()),
        client_frame(GetNodeStatus::default()),
    ]
    .iter()
    .map(|request| frame::encode(request).expect("frame"))
    .collect();
    originals.extend(golden_frames());
    let lock = frame::encode(&client_frame(Lock::default())).expect("frame");
    let mut with_lock = originals.clone();
    with_lock.push(lock);
    let known = phone();
    tokio::join!(
        send_noise(&node, &stranger, 1, &with_lock),
        send_noise(&node, &known, 2, &originals),
    );
    assert_eq!(node.open_grants().await, 0);
    assert_eq!(node.clients().await, [phone().id().to_string()]);
    node.app.assert_untouched();
    node.other_app.assert_untouched();
    node.clock.advance(Duration::from_secs(4));
    let mut channel: Channel<TcpStream> = node.dial(&phone()).await;
    channel.approve(&phone(), phone().opening(HOUR)).await;
    echo(&mut node.dial(&phone()).await.open(APP).await, b"alive").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_socket_survives_damaged_messages() {
    let relay = RelayProcess::start().await;
    let node = node_on(&relay).await;
    node.enrol(&phone()).await;
    let originals = golden_frames();
    for seed in SEEDS {
        let mut noise = Noise::new(seed);
        for round in 0..NETWORK_ROUNDS {
            let socket = ["tasks.tasks.sock", "tasks.signals.sock"][round % 2];
            let stream = UnixStream::connect(node.folder().join(socket)).await;
            let mut stream = stream.expect("socket");
            let _cut = stream.write_all(&noise.input(&originals)).await;
            let _cut = stream.shutdown().await;
            let _cut = in_time("an end", stream.read_to_end(&mut Vec::new())).await;
        }
    }
    let mut channel = node.dial(&phone()).await;
    channel.approve(&phone(), phone().opening(HOUR)).await;
    assert_eq!(node.open_grants().await, 1);
}
