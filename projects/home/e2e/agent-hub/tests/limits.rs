use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{
    APP, Device, denial, echo, ends, is_cut, laptop, open_app, phone, recorded_hello,
};
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{HOUR, PATIENCE, eventually, usage};
use hub_connector::channels::{Channels, Endpoint, TcpDialers};
use hub_guard::platform::SystemClock;
use hub_protocol::channel::{DenyCode, ListGrants};
use hub_protocol::contract::MAX_FRAME_BYTES;
use hub_protocol::key::AppId;
use hub_testing::signer;
use hub_transport::ByteStream;
use hub_transport::tls::Secured;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval};

const RELAY_KIB: u64 = 64 * 1024;
const ADDED_ROUND_TRIP: Duration = Duration::from_millis(10);
const USABLE: Duration = Duration::from_secs(1);
const BETWEEN_STRANGERS: Duration = Duration::from_millis(20);
const SPARE_DESCRIPTORS: usize = 4;

struct Lab {
    relay: RelayProcess,
    node: TestNode,
}

async fn lab(manner: Manner) -> Lab {
    let relay = RelayProcess::start().await;
    let app = RecordingApp::start(manner).await;
    let clock = NodeClock::System(SystemClock);
    let node = TestNode::join(&relay, app, clock).await;
    for device in [phone(), laptop()] {
        let mut channel = node.enrol(&device).await;
        channel.approve(&device, device.opening(HOUR)).await;
    }
    Lab { relay, node }
}

impl Lab {
    async fn open(&self, device: &Device) -> Secured<TcpStream> {
        self.node.dial(device).await.open(APP).await
    }

    async fn settles_at(&self, descriptors: usize) {
        eventually("descriptors are released", PATIENCE, async || {
            self.relay.usage().descriptors <= descriptors + SPARE_DESCRIPTORS
        })
        .await;
        assert!(self.relay.usage().resident_kib < RELAY_KIB);
    }
}

async fn round_trip(stream: &mut impl ByteStream) -> Duration {
    let started = Instant::now();
    echo(stream, b"a line of terminal input").await;
    started.elapsed()
}

async fn median_round_trip(stream: &mut impl ByteStream) -> Duration {
    let mut times = Vec::new();
    for _ in 0..200 {
        times.push(round_trip(stream).await);
    }
    times.sort_unstable();
    times[times.len() / 2]
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_relay_is_small_and_adds_little_delay() {
    let lab = lab(Manner::Echo).await;
    assert!(lab.relay.usage().resident_kib < RELAY_KIB);
    let direct = TcpStream::connect(lab.node.app.address).await;
    let direct = median_round_trip(&mut direct.expect("app")).await;
    let through = median_round_trip(&mut lab.open(&phone()).await).await;
    assert!(
        through.saturating_sub(direct) < ADDED_ROUND_TRIP,
        "{direct:?} {through:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_idle_connections_leaves_sessions_usable() {
    let lab = lab(Manner::Echo).await;
    let mut stream = lab.open(&phone()).await;
    echo(&mut stream, b"before").await;
    let calm = lab.relay.usage();
    let mut flood = Vec::new();
    for _ in 0..150 {
        for port in [lab.relay.ports.nodes, lab.relay.ports.clients] {
            flood.push(TcpStream::connect(port).await.expect("relay"));
        }
        if flood.len() % 50 == 0 {
            assert!(round_trip(&mut stream).await < USABLE);
        }
    }
    assert!(lab.relay.usage().descriptors <= calm.descriptors + flood.len());
    let mut cut = JoinSet::new();
    for mut idle in flood {
        cut.spawn(async move { is_cut(&mut idle).await });
    }
    assert!(cut.join_all().await.into_iter().all(|cut| cut));
    assert!(round_trip(&mut stream).await < USABLE);
    lab.settles_at(calm.descriptors).await;
    echo(&mut lab.open(&laptop()).await, b"after").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hello_sent_drop_by_drop_is_cut_off() {
    let lab = lab(Manner::Echo).await;
    let calm = lab.relay.usage();
    let mut dripping = JoinSet::new();
    for port in [lab.relay.ports.nodes, lab.relay.ports.clients] {
        dripping.spawn(async move {
            let stream = TcpStream::connect(port).await.expect("relay");
            let (mut reader, mut writer) = stream.into_split();
            let mut drops = interval(Duration::from_millis(100));
            let drip = async {
                writer.write_all(&[22, 3, 1, 2, 0, 1, 0, 1, 252]).await?;
                loop {
                    drops.tick().await;
                    writer.write_all(&[3]).await?;
                }
            };
            let end = async { reader.read(&mut [0; 1]).await };
            let cut = async {
                tokio::select! {
                    error = drip => { let _: std::io::Result<()> = error; }
                    _ = end => {}
                }
            };
            tokio::time::timeout(PATIENCE, cut).await.is_ok()
        });
    }
    assert!(dripping.join_all().await.into_iter().all(|cut| cut));
    lab.settles_at(calm.descriptors).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handshake_that_never_continues_gives_its_place_back() {
    const SILENT: usize = 16;
    let lab = lab(Manner::Echo).await;
    let mut stream = lab.open(&laptop()).await;
    let calm = lab.relay.usage();
    let hello = recorded_hello(&lab.node.id()).await;
    let mut silent = JoinSet::new();
    for _ in 0..SILENT {
        let mut started = TcpStream::connect(lab.relay.ports.clients)
            .await
            .expect("relay");
        started.write_all(&hello).await.expect("a hello");
        silent.spawn(async move {
            let answer = ends(&mut started).await;
            answer.unwrap_or_default().len()
        });
    }
    assert!(round_trip(&mut stream).await < USABLE);
    for answered in silent.join_all().await {
        assert!(answered > 0, "the guard saw the hello");
    }
    lab.settles_at(calm.descriptors).await;
    echo(&mut lab.open(&phone()).await, b"after").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_finds_a_place_while_many_others_begin() {
    const STREAMS_PER_NODE: usize = 64;
    const SESSIONS: usize = 20;
    let lab = lab(Manner::Echo).await;
    let mut stream = lab.open(&laptop()).await;
    let calm = lab.relay.usage();
    let hello: Arc<[u8]> = recorded_hello(&lab.node.id()).await.into();
    let begun = Arc::new(AtomicUsize::new(0));
    let beginning = tokio::spawn(keep_beginning(
        lab.relay.ports.clients,
        hello,
        begun.clone(),
    ));
    eventually("strangers want every place", PATIENCE, async || {
        begun.load(Ordering::Relaxed) > 2 * STREAMS_PER_NODE
    })
    .await;
    let client = Channels::new(TcpDialers, signer(phone().seed), PATIENCE).expect("client");
    let endpoint = Endpoint {
        node_key: lab.node.key,
        relay_address: lab.relay.ports.clients.to_string(),
    };
    let app = AppId::parse(APP).expect("app");
    for _ in 0..SESSIONS {
        let asked = Instant::now();
        let opened = client.open_app(&endpoint, &app).await;
        assert!(asked.elapsed() < USABLE, "{:?}", asked.elapsed());
        echo(&mut opened.expect("a session").stream, b"a new session").await;
        assert!(round_trip(&mut stream).await < USABLE);
    }
    beginning.abort();
    assert!(beginning.await.expect_err("still going on").is_cancelled());
    lab.settles_at(calm.descriptors).await;
}

async fn keep_beginning(relay: SocketAddr, hello: Arc<[u8]>, begun: Arc<AtomicUsize>) {
    let mut pace = interval(BETWEEN_STRANGERS);
    pace.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut open = JoinSet::new();
    loop {
        pace.tick().await;
        let (hello, begun) = (hello.clone(), begun.clone());
        open.spawn(async move {
            let mut started = TcpStream::connect(relay).await.expect("relay");
            if started.write_all(&hello).await.is_ok() {
                begun.fetch_add(1, Ordering::Relaxed);
                let _end = started.read_to_end(&mut Vec::new()).await;
            }
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_frame_ends_only_its_own_connection() {
    let lab = lab(Manner::Echo).await;
    let mut stream = lab.open(&laptop()).await;
    let stranger = Device {
        seed: 77,
        ..phone()
    };
    let too_long = u32::try_from(MAX_FRAME_BYTES + 1).expect("length");
    for device in [phone(), stranger] {
        for length in [too_long, u32::MAX] {
            let mut channel = lab.node.dial(&device).await.into_stream();
            channel
                .write_all(&length.to_be_bytes())
                .await
                .expect("sent");
            let _cut = channel.write_all(&[0; 64 * 1024]).await;
            let answer = ends(&mut channel).await.unwrap_or_default();
            assert!(answer.len() < 64, "{}", answer.len());
        }
    }
    echo(&mut stream, b"unaffected").await;
    assert_eq!(lab.node.app.seen().received, b"unaffected");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_client_cannot_take_every_place() {
    const CHANNELS_PER_CLIENT: usize = 32;
    let lab = lab(Manner::Echo).await;
    let calm = (lab.relay.usage().descriptors, usage::own_descriptors());
    let mut held = Vec::new();
    let mut refused = 0;
    for _ in 0..CHANNELS_PER_CLIENT + 4 {
        let mut channel = lab.node.dial(&phone()).await;
        channel.send(ListGrants::default()).await;
        let answer = channel.frame().await.expect("an answer");
        match answer.response.expect("a response") {
            hub_protocol::channel::guard_frame::Response::Grants(_) => held.push(channel),
            response => {
                assert_eq!(denial(&response), DenyCode::DENY_CODE_LIMIT_REACHED);
                refused += 1;
            }
        }
    }
    assert!(refused >= 4 && held.len() <= CHANNELS_PER_CLIENT);
    echo(&mut lab.open(&laptop()).await, b"another client").await;
    drop(held);
    lab.settles_at(calm.0).await;
    eventually("the guard releases descriptors", PATIENCE, async || {
        usage::own_descriptors() <= calm.1 + SPARE_DESCRIPTORS
    })
    .await;
    let mut channel = lab.node.dial(&phone()).await;
    let code = channel.refused(open_app("unknown")).await;
    assert_eq!(code, DenyCode::DENY_CODE_APP_UNKNOWN);
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_that_do_not_read_hold_little_memory() {
    const HELD_PER_STREAM: usize = 8 * 1024 * 1024;
    let lab = lab(Manner::Flood).await;
    let calm = lab.relay.usage();
    let mut deaf = Vec::new();
    for _ in 0..8 {
        deaf.push(lab.open(&phone()).await);
    }
    let sent = lab.node.app.until_stalled().await;
    assert!(sent < deaf.len() * HELD_PER_STREAM, "{sent}");
    assert!(lab.relay.usage().resident_kib < RELAY_KIB);
    let mut channel = lab.node.dial(&laptop()).await;
    let started = Instant::now();
    channel.ask(ListGrants::default()).await;
    assert!(started.elapsed() < USABLE);
    drop(deaf);
    lab.node.app.until("all close", |seen| seen.open == 0).await;
    lab.settles_at(calm.descriptors).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_half_open_stream_ends_with_either_side() {
    let lab = lab(Manner::Echo).await;
    let calm = lab.relay.usage();
    let mut finished = lab.open(&phone()).await;
    echo(&mut finished, b"last words").await;
    finished.shutdown().await.expect("shutdown");
    assert_eq!(ends(&mut finished).await.expect("a clean end"), b"");
    drop(lab.open(&phone()).await);
    lab.node
        .app
        .until("both close", |seen| seen.open == 0)
        .await;
    lab.settles_at(calm.descriptors).await;

    let deaf_app = self::lab(Manner::Deaf).await;
    let mut waiting = deaf_app.open(&phone()).await;
    waiting.write_all(b"no answer").await.expect("write");
    drop(waiting);
    let left = deaf_app.node.open_grants().await;
    assert_eq!(left, 2);
}
