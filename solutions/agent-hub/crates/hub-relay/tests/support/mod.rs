#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hub_identity::signer::Signer as _;
use hub_protocol::common::Signal;
use hub_protocol::key::{KeyDigest, NodeId};
use hub_protocol::port::{BootTime, Clock, SignalSink, SignalUndelivered};
use hub_relay::metrics::Metrics;
use hub_relay::relay::{Relay, RelayLimits};
use hub_relay::store::Store;
use hub_testing::{MemorySignals, TestSigner, signer};
use hub_transport::Tunnel as _;
use hub_transport::channel::{ChannelAcceptor, ChannelConnector};
use hub_transport::dialer::TcpRelayDialer;
use hub_transport::join_token::JoinToken;
use hub_transport::tls::{AnyKey, Secured, TlsIdentity};
use hub_transport::tunnel::{DEFAULT_MAX_STREAMS, RelayTunnel, TunnelConfig, TunnelStatus};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout};

pub const RELAY_SEED: u8 = 250;
pub const CLIENT_SEED: u8 = 251;
pub const TUNNEL_SEEDS: u8 = 100;
pub const PATIENCE: Duration = Duration::from_secs(10);

pub struct RunningClock(Instant);

impl RunningClock {
    pub fn start() -> Arc<Self> {
        Arc::new(Self(Instant::now()))
    }
}

impl Clock for RunningClock {
    fn boot_time(&self) -> BootTime {
        BootTime::since_boot(self.0.elapsed())
    }

    fn wall_time(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[derive(Clone, Default)]
pub struct SharedSignals(pub Arc<MemorySignals>);

impl SignalSink for SharedSignals {
    async fn deliver(&self, signal: Signal) -> Result<(), SignalUndelivered> {
        self.0.deliver(signal).await
    }
}

pub struct TestRelay {
    pub relay: Relay<SharedSignals>,
    pub store: Arc<Store>,
    pub signals: SharedSignals,
    pub metrics: Arc<Metrics>,
    pub nodes: SocketAddr,
    pub clients: SocketAddr,
}

pub fn relay_key() -> KeyDigest {
    signer(RELAY_SEED).public_key().digest()
}

pub fn node_id(seed: u8) -> NodeId {
    NodeId::from(signer(seed).public_key().digest())
}

pub async fn start(limits: RelayLimits) -> TestRelay {
    let store = Arc::new(Store::open_in_memory().expect("store"));
    let any = "127.0.0.1:0".parse().expect("address");
    start_at(limits, store, any, any).await
}

pub async fn start_at(
    limits: RelayLimits,
    store: Arc<Store>,
    nodes: SocketAddr,
    clients: SocketAddr,
) -> TestRelay {
    let nodes = TcpListener::bind(nodes).await.expect("node port");
    let clients = TcpListener::bind(clients).await.expect("client port");
    let (node_address, client_address) = (
        nodes.local_addr().expect("address"),
        clients.local_addr().expect("address"),
    );
    let signals = SharedSignals::default();
    let metrics = Arc::new(Metrics::default());
    let relay = Relay::new(
        Arc::new(signer(RELAY_SEED)),
        store.clone(),
        signals.clone(),
        limits,
        metrics.clone(),
    )
    .expect("relay");
    relay.start(nodes, clients);
    TestRelay {
        relay,
        store,
        signals,
        metrics,
        nodes: node_address,
        clients: client_address,
    }
}

impl TestRelay {
    pub async fn token(&self) -> JoinToken {
        self.token_from(SystemTime::now()).await
    }

    pub async fn token_from(&self, created: SystemTime) -> JoinToken {
        let token = JoinToken::generate();
        let digest = Sha256::digest(token.as_bytes()).into();
        assert!(self.store.add_token(digest, created).await.expect("token"));
        token
    }

    pub fn tunnel(&self, seed: u8, join: Option<JoinToken>) -> RelayTunnel {
        RelayTunnel::start(
            TunnelConfig {
                relay_address: self.nodes.to_string(),
                relay_key: relay_key(),
                join,
                max_streams: DEFAULT_MAX_STREAMS,
            },
            Arc::new(signer(seed)),
            Arc::new(signer(seed + TUNNEL_SEEDS)),
            RunningClock::start(),
        )
        .expect("tunnel")
    }

    pub async fn joined(&self, seed: u8) -> Arc<RelayTunnel> {
        let tunnel = self.tunnel(seed, Some(self.token().await));
        wait_for(&tunnel, TunnelStatus::Online).await;
        Arc::new(tunnel)
    }

    pub async fn echo_node(&self, seed: u8) -> Arc<RelayTunnel> {
        let tunnel = self.joined(seed).await;
        serve_echo(tunnel.clone(), seed);
        tunnel
    }

    pub fn connector(&self, seed: u8, hold: Duration) -> ChannelConnector<TcpRelayDialer> {
        ChannelConnector::new(
            TcpRelayDialer::new(self.clients.to_string(), hold),
            &identity(CLIENT_SEED),
            signer(seed).public_key().digest(),
            hold,
        )
        .expect("connector")
    }

    pub async fn connect(&self, seed: u8) -> Secured<TcpStream> {
        self.connector(seed, PATIENCE)
            .connect()
            .await
            .expect("channel")
    }
}

pub fn identity(seed: u8) -> TlsIdentity {
    TlsIdentity::new(Arc::<TestSigner>::new(signer(seed))).expect("identity")
}

pub async fn wait_for(tunnel: &RelayTunnel, wanted: TunnelStatus) {
    let mut status = tunnel.status();
    let reached = status.wait_for(|status| *status == wanted);
    timeout(PATIENCE, reached)
        .await
        .expect("status in time")
        .expect("status");
}

pub fn serve_echo(tunnel: Arc<RelayTunnel>, seed: u8) {
    let acceptor = ChannelAcceptor::new(&identity(seed), Arc::new(AnyKey)).expect("acceptor");
    tokio::spawn(async move {
        while let Ok(stream) = tunnel.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(secured) = acceptor.accept(stream).await {
                    let (mut reader, mut writer) = tokio::io::split(secured);
                    let _copied = tokio::io::copy(&mut reader, &mut writer).await;
                    let _closed = writer.shutdown().await;
                }
            });
        }
    });
}

pub async fn echo(channel: &mut Secured<TcpStream>, payload: &[u8]) -> std::io::Result<Duration> {
    let started = Instant::now();
    channel.write_all(payload).await?;
    channel.flush().await?;
    let mut answer = vec![0; payload.len()];
    timeout(PATIENCE, channel.read_exact(&mut answer)).await??;
    assert_eq!(answer, payload);
    Ok(started.elapsed())
}
