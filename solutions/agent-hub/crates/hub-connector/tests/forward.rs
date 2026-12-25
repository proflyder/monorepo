mod support;

use std::io::ErrorKind;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use hub_connector::Owner;
use hub_connector::agent::Agent;
use hub_connector::channels::TcpDialers;
use hub_connector::forward::{BindError, Refusal};
use hub_connector::registry::RegistryStore;
use hub_connector::session::CallError;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::DenyCode;
use hub_protocol::port::{BootTime, Clock};
use hub_relay::metrics::Metrics;
use hub_relay::relay::{Relay, RelayLimits};
use hub_relay::store::Store;
use hub_testing::{MemorySignals, signer};
use hub_transport::channel::ChannelError;
use hub_transport::join_token::JoinToken;
use hub_transport::tunnel::{DEFAULT_MAX_STREAMS, RelayTunnel, TunnelConfig, TunnelStatus};
use hub_transport::{TransportError, Tunnel as _};
use sha2::{Digest as _, Sha256};
use support::{FakeNode, HOLD, PATIENCE, agent, echo, free_port, is_cut, node_entry, registry};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const HOUR: Duration = Duration::from_secs(3600);
const NODE_HOST: [u8; 4] = [127, 0, 0, 2];
const NODE: u8 = 1;
const RELAY: u8 = 250;

async fn connect(port: u16) -> TcpStream {
    TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("local connection")
}

async fn listening(agent: &Agent<TcpDialers>, node: &FakeNode, relay: std::net::SocketAddr) -> u16 {
    let port = free_port();
    let entry = node_entry("shop", node.endpoint(relay), NODE_HOST, port);
    agent.apply(&registry(vec![entry])).await;
    assert_eq!(agent.states()[0].problem, None);
    port
}

#[tokio::test]
async fn an_allowed_program_reaches_the_app_under_a_grant() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    node.grant(HOUR);
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, relay).await;
    let payload: Vec<u8> = (0..1_000_000_u32).map(|value| value as u8).collect();
    let (mut reader, mut writer) = connect(port).await.into_split();
    let sent = payload.clone();
    let sending = tokio::spawn(async move {
        writer.write_all(&sent).await.expect("write");
        writer.shutdown().await.expect("shutdown");
    });
    let mut received = Vec::new();
    tokio::time::timeout(PATIENCE, reader.read_to_end(&mut received))
        .await
        .expect("in time")
        .expect("a clean end");
    sending.await.expect("sender");
    assert!(received == payload, "{} bytes", received.len());
    assert!(refusals.all().is_empty());
}

#[tokio::test]
async fn foreign_and_unknown_programs_never_reach_the_node() {
    for (owner, refusal) in [
        (Owner::OtherApp, Refusal::ForeignProgram),
        (Owner::Unknown, Refusal::UnknownProgram),
    ] {
        let node = FakeNode::enrolled(NODE);
        let relay = node.listen().await;
        node.grant(HOUR);
        let (agent, refusals) = agent(owner, HOLD);
        let port = listening(&agent, &node, relay).await;
        let mut stream = connect(port).await;
        assert!(is_cut(&mut stream).await);
        assert_eq!(refusals.first().await, refusal);
        assert_eq!(node.connections.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn an_owner_check_that_panics_refuses() {
    struct Broken;

    impl hub_connector::OwnerCheck for Broken {
        fn owner(&self, _: hub_connector::LoopbackPeer) -> Owner {
            panic!("the lookup failed");
        }
    }

    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    let (agent, refusals) = support::agent_with(Arc::new(Broken), Arc::new(support::OneHost), HOLD);
    let port = listening(&agent, &node, relay).await;
    assert!(is_cut(&mut connect(port).await).await);
    assert_eq!(refusals.first().await, Refusal::UnknownProgram);
}

#[tokio::test]
async fn without_a_grant_the_connection_ends_at_once_and_no_byte_passes() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, relay).await;
    let started = Instant::now();
    let mut stream = connect(port).await;
    let _sent = stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
    assert!(is_cut(&mut stream).await);
    assert!(started.elapsed() < Duration::from_secs(2));
    let no_grant = Refusal::Node(CallError::Denied(DenyCode::DENY_CODE_NO_GRANT));
    assert_eq!(refusals.first().await, no_grant);
    assert!(node.received().is_empty());
}

#[tokio::test]
async fn a_relay_that_leads_to_another_node_is_noticed_at_once() {
    let node = FakeNode::enrolled(NODE);
    let impostor = FakeNode::enrolled(2);
    impostor.grant(HOUR);
    let replaced_relay = impostor.listen().await;
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, replaced_relay).await;
    let started = Instant::now();
    let mut stream = connect(port).await;
    let _sent = stream.write_all(b"secret").await;
    assert!(is_cut(&mut stream).await);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        refusals.first().await,
        Refusal::Node(CallError::Channel(ChannelError::WrongNode))
    );
    assert!(impostor.received().is_empty());
}

#[tokio::test]
async fn a_grant_that_expires_cuts_the_stream_and_the_next_one() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    node.grant(Duration::from_secs(1));
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, relay).await;
    let mut stream = connect(port).await;
    echo(&mut stream, b"before").await.expect("echo");
    let started = Instant::now();
    assert!(is_cut(&mut stream).await);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(is_cut(&mut connect(port).await).await);
    let no_grant = Refusal::Node(CallError::Denied(DenyCode::DENY_CODE_NO_GRANT));
    assert_eq!(refusals.first().await, no_grant);
}

#[tokio::test]
async fn an_unreachable_relay_ends_the_connection_after_the_hold_time() {
    let node = FakeNode::enrolled(NODE);
    let closed = ([127, 0, 0, 1], free_port()).into();
    let (agent, refusals) = agent(Owner::AllowedApp, Duration::from_secs(1));
    let port = listening(&agent, &node, closed).await;
    let started = Instant::now();
    assert!(is_cut(&mut connect(port).await).await);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(
        refusals.first().await,
        Refusal::Node(CallError::Channel(TransportError::Unreachable.into()))
    );
}

#[tokio::test]
async fn a_taken_port_is_reported_and_used_once_it_is_free() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    node.grant(HOUR);
    let taken = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = taken.local_addr().expect("address").port();
    let (agent, _) = agent(Owner::AllowedApp, HOLD);
    let nodes = registry(vec![node_entry(
        "shop",
        node.endpoint(relay),
        NODE_HOST,
        port,
    )]);
    agent.apply(&nodes).await;
    assert_eq!(agent.states()[0].problem, Some(BindError::Taken));
    drop(taken);
    agent.apply(&nodes).await;
    assert_eq!(agent.states()[0].problem, None);
    echo(&mut connect(port).await, b"free").await.expect("echo");
}

#[tokio::test]
async fn an_address_stays_held_while_access_is_closed() {
    let node = FakeNode::enrolled(NODE);
    let closed = ([127, 0, 0, 1], free_port()).into();
    let (agent, refusals) = agent(Owner::AllowedApp, Duration::ZERO);
    let port = listening(&agent, &node, closed).await;
    for _ in 0..3 {
        assert!(is_cut(&mut connect(port).await).await);
        let taken = TcpListener::bind(("127.0.0.1", port)).await;
        assert_eq!(taken.expect_err("held").kind(), ErrorKind::AddrInUse);
    }
    assert_eq!(refusals.all().len(), 3);
}

#[tokio::test]
async fn forgetting_a_node_closes_its_port_and_streams() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    node.grant(HOUR);
    let (agent, _) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, relay).await;
    let mut stream = connect(port).await;
    echo(&mut stream, b"open").await.expect("echo");
    agent.apply(&registry(vec![])).await;
    assert!(is_cut(&mut stream).await);
    let refused = TcpStream::connect(("127.0.0.1", port)).await;
    let kind = refused.expect_err("a closed port").kind();
    assert_eq!(kind, ErrorKind::ConnectionRefused);
}

#[tokio::test]
async fn a_damaged_list_closes_all_access_and_keeps_the_addresses() {
    let node = FakeNode::enrolled(NODE);
    let relay = node.listen().await;
    node.grant(HOUR);
    let directory = tempfile::tempdir().expect("directory");
    let store = RegistryStore::open(directory.path()).expect("store");
    let port = free_port();
    store
        .update(|nodes| {
            *nodes = registry(vec![node_entry(
                "shop",
                node.endpoint(relay),
                NODE_HOST,
                port,
            )]);
            Ok(())
        })
        .expect("update");
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let stop = CancellationToken::new();
    let damage = async {
        while agent.states().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut stream = connect(port).await;
        echo(&mut stream, b"open").await.expect("echo");
        let list = directory.path().join("nodes.json");
        let whole = std::fs::read(&list).expect("list");
        std::fs::write(&list, "{").expect("write");
        assert!(is_cut(&mut stream).await);
        for _ in 0..3 {
            assert!(is_cut(&mut connect(port).await).await);
            let taken = TcpListener::bind(("127.0.0.1", port)).await;
            assert_eq!(taken.expect_err("held").kind(), ErrorKind::AddrInUse);
        }
        assert_eq!(refusals.first().await, Refusal::Suspended);
        std::fs::write(&list, whole).expect("write");
        tokio::time::timeout(PATIENCE, async {
            while echo(&mut connect(port).await, b"again").await.is_err() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("open again");
        stop.cancel();
    };
    let (followed, ()) = tokio::join!(agent.follow(&store, stop.clone()), damage);
    followed.expect("agent");
}

struct RunningClock(Instant);

impl Clock for RunningClock {
    fn boot_time(&self) -> BootTime {
        BootTime::since_boot(self.0.elapsed())
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }
}

struct RealRelay {
    relay: Relay<MemorySignals>,
    nodes: std::net::SocketAddr,
    clients: std::net::SocketAddr,
}

async fn start_relay(store: &Arc<Store>, nodes: &str, clients: &str) -> RealRelay {
    let nodes = TcpListener::bind(nodes).await.expect("node port");
    let clients = TcpListener::bind(clients).await.expect("client port");
    let (node_address, client_address) = (nodes.local_addr(), clients.local_addr());
    let relay = Relay::new(
        Arc::new(signer(RELAY)),
        store.clone(),
        MemorySignals::default(),
        RelayLimits::default(),
        Arc::new(Metrics::default()),
    )
    .expect("relay");
    relay.start(nodes, clients);
    RealRelay {
        relay,
        nodes: node_address.expect("address"),
        clients: client_address.expect("address"),
    }
}

async fn join(node: &Arc<FakeNode>, relay: &RealRelay, store: &Store) -> Arc<RelayTunnel> {
    let token = JoinToken::generate();
    let digest = Sha256::digest(token.as_bytes()).into();
    let added = store.add_token(digest, SystemTime::now()).await;
    assert!(added.expect("token"));
    let config = TunnelConfig {
        relay_address: relay.nodes.to_string(),
        relay_key: signer(RELAY).public_key().digest(),
        join: Some(token),
        max_streams: DEFAULT_MAX_STREAMS,
    };
    let clock = Arc::new(RunningClock(Instant::now()));
    let (key, tunnel_key) = (Arc::new(signer(NODE)), Arc::new(signer(101)));
    let tunnel = RelayTunnel::start(config, key, tunnel_key, clock).expect("tunnel");
    let tunnel = Arc::new(tunnel);
    let mut status = tunnel.status();
    let online = status.wait_for(|status| *status == TunnelStatus::Online);
    tokio::time::timeout(PATIENCE, online)
        .await
        .expect("in time")
        .expect("status");
    let (serving, node) = (tunnel.clone(), node.clone());
    tokio::spawn(async move {
        while let Ok(stream) = serving.accept().await {
            node.accept(stream);
        }
    });
    tunnel
}

#[tokio::test]
async fn a_local_connection_waits_for_a_restarting_relay() {
    let node = FakeNode::enrolled(NODE);
    node.grant(HOUR);
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let relay = start_relay(&store, "127.0.0.1:0", "127.0.0.1:0").await;
    let _tunnel = join(&node, &relay, &store).await;
    let (agent, refusals) = agent(Owner::AllowedApp, HOLD);
    let port = listening(&agent, &node, relay.clients).await;
    let mut before = connect(port).await;
    echo(&mut before, b"before").await.expect("echo");

    relay.relay.shutdown(Duration::ZERO).await;
    assert!(is_cut(&mut before).await);
    let (nodes, clients) = (relay.nodes.to_string(), relay.clients.to_string());
    drop(relay);
    let mut waiting = connect(port).await;
    waiting.write_all(b"after").await.expect("write");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let _relay = start_relay(&store, &nodes, &clients).await;
    let mut answer = [0; 5];
    tokio::time::timeout(PATIENCE, waiting.read_exact(&mut answer))
        .await
        .expect("in time")
        .expect("the same connection");
    assert_eq!(&answer, b"after");
    assert!(refusals.all().is_empty());
}

#[tokio::test]
async fn an_offline_node_is_reported_as_offline() {
    let node = FakeNode::enrolled(NODE);
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let relay = start_relay(&store, "127.0.0.1:0", "127.0.0.1:0").await;
    let (agent, refusals) = agent(Owner::AllowedApp, Duration::from_secs(1));
    let port = listening(&agent, &node, relay.clients).await;
    assert!(is_cut(&mut connect(port).await).await);
    assert_eq!(
        refusals.first().await,
        Refusal::Node(CallError::Channel(TransportError::NodeOffline.into()))
    );
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[tokio::test]
async fn cookies_of_one_node_never_reach_another_with_the_same_port_and_path() {
    use std::collections::HashMap;
    use std::net::Ipv4Addr;

    use hub_connector::forward::StdBinder;

    let (first, second) = (FakeNode::enrolled(1), FakeNode::enrolled(2));
    let (first_relay, second_relay) = (first.listen().await, second.listen().await);
    first.grant(HOUR);
    second.grant(HOUR);
    let mut nodes = hub_connector::registry::Registry::default();
    for endpoint in [first.endpoint(first_relay), second.endpoint(second_relay)] {
        nodes
            .add(endpoint, None, "node", vec![support::app()])
            .expect("node");
    }
    let owner = Arc::new(hub_testing::FixedOwner(Owner::AllowedApp));
    let (agent, _) = support::agent_with(owner, Arc::new(StdBinder), HOLD);
    agent.apply(&nodes).await;
    let states = agent.states();
    assert!(states.iter().all(|state| state.problem.is_none()));
    let address = |place: usize| states[place].route.address;
    assert_eq!(address(0).port(), address(1).port());

    let mut jar: HashMap<Ipv4Addr, &str> = HashMap::new();
    for (place, cookie) in [(0, "session=first"), (1, "session=second")] {
        assert!(!jar.contains_key(address(place).ip()));
        jar.insert(*address(place).ip(), cookie);
    }
    for place in [0, 1] {
        let cookie = jar[address(place).ip()];
        let request = format!("GET /state HTTP/1.1\r\nCookie: {cookie}\r\n\r\n");
        let mut stream = TcpStream::connect(address(place)).await.expect("connect");
        echo(&mut stream, request.as_bytes()).await.expect("echo");
    }
    let text = |node: &FakeNode| String::from_utf8(node.received()).expect("text");
    assert!(text(&first).contains("first") && !text(&first).contains("second"));
    assert!(text(&second).contains("second") && !text(&second).contains("first"));
}
