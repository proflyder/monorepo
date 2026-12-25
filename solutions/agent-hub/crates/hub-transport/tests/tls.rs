use std::sync::{Arc, Mutex};

use hub_identity::signer::Signer as _;
use hub_protocol::key::{KeyDigest, NodeId};
use hub_testing::signer;
use hub_transport::channel::{ChannelAcceptor, ChannelConnector, ChannelError};
use hub_transport::tls::{
    AnyKey, CHANNEL, PeerCheck, PinnedKey, Profile, Secured, TUNNEL, TlsClient, TlsError,
    TlsIdentity, TlsServer,
};
use hub_transport::{RelayDialer, TransportError};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, copy_bidirectional, duplex};
use tokio::time::Duration;

const NODE: u8 = 1;
const CLIENT: u8 = 2;
const OTHER: u8 = 3;
const BUFFER: usize = 64 * 1024;
const HOLD: Duration = Duration::from_secs(2);

type Pair = (
    Result<Secured<DuplexStream>, TlsError>,
    Result<Secured<DuplexStream>, TlsError>,
);

fn digest(seed: u8) -> KeyDigest {
    signer(seed).public_key().digest()
}

fn identity(seed: u8) -> TlsIdentity {
    TlsIdentity::new(Arc::new(signer(seed))).expect("identity")
}

fn pin(seed: u8) -> Arc<dyn PeerCheck> {
    Arc::new(PinnedKey(digest(seed)))
}

async fn handshake(client: &TlsClient, server: &TlsServer) -> Pair {
    let (near, far) = duplex(BUFFER);
    tokio::join!(client.connect(near), server.accept(far))
}

fn sides(profiles: (Profile, Profile), pins: (u8, u8)) -> (TlsClient, TlsServer) {
    (
        TlsClient::new(profiles.0, &identity(CLIENT), pin(pins.0)).expect("client"),
        TlsServer::new(profiles.1, &identity(NODE), pin(pins.1)).expect("server"),
    )
}

#[tokio::test]
async fn both_sides_see_the_pinned_key_and_the_same_exporter() {
    let (client, server) = sides((CHANNEL, CHANNEL), (NODE, CLIENT));
    let (near, far) = handshake(&client, &server).await;
    let (mut near, mut far) = (near.expect("client"), far.expect("server"));
    assert_eq!(near.peer_key(), signer(NODE).public_key());
    assert_eq!(far.peer_key(), signer(CLIENT).public_key());
    assert_eq!(near.exporter(), far.exporter());
    near.write_all(b"ping").await.expect("write");
    near.flush().await.expect("flush");
    let mut received = [0; 4];
    far.read_exact(&mut received).await.expect("read");
    assert_eq!(&received, b"ping");

    let (again, _far) = handshake(&client, &server).await;
    assert_ne!(again.expect("client").exporter(), near.exporter());
}

#[tokio::test]
async fn a_wrong_key_on_either_side_ends_the_handshake() {
    let (client, server) = sides((CHANNEL, CHANNEL), (OTHER, CLIENT));
    let (near, far) = handshake(&client, &server).await;
    assert_eq!(near.err(), Some(TlsError::PeerRefused));
    assert!(far.is_err());

    let (client, server) = sides((CHANNEL, CHANNEL), (NODE, OTHER));
    let (near, far) = handshake(&client, &server).await;
    assert_eq!(far.err(), Some(TlsError::PeerRefused));
    let mut near = near.expect("a TLS 1.3 client finishes first");
    assert!(near.read_u8().await.is_err());
}

#[tokio::test]
async fn a_tunnel_and_a_channel_cannot_be_mixed_up() {
    let (client, server) = sides((TUNNEL, CHANNEL), (NODE, CLIENT));
    let (near, far) = handshake(&client, &server).await;
    assert!(near.is_err());
    assert!(far.is_err());
}

struct PipeDialer(ChannelAcceptor, Arc<Mutex<Vec<Result<(), TlsError>>>>);

impl RelayDialer for PipeDialer {
    type Stream = DuplexStream;

    async fn dial(&self, _: &NodeId) -> Result<DuplexStream, TransportError> {
        let (near, far) = duplex(BUFFER);
        let (acceptor, outcomes) = (self.0.clone(), self.1.clone());
        tokio::spawn(async move {
            let outcome = acceptor.accept(far).await.map(drop);
            outcomes.lock().expect("outcomes").push(outcome);
        });
        Ok(near)
    }
}

#[tokio::test]
async fn a_relay_that_swaps_nodes_gets_no_channel_and_no_retry() {
    let acceptor = ChannelAcceptor::new(&identity(OTHER), Arc::new(AnyKey)).expect("acceptor");
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    let dialer = PipeDialer(acceptor, outcomes.clone());
    let connector =
        ChannelConnector::new(dialer, &identity(CLIENT), digest(NODE), HOLD).expect("connector");
    let error = connector.connect().await.err();
    assert_eq!(error, Some(ChannelError::WrongNode));
    tokio::task::yield_now().await;
    let outcomes = outcomes.lock().expect("outcomes").clone();
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].is_err());
}

struct AlertDialer;

impl RelayDialer for AlertDialer {
    type Stream = DuplexStream;

    async fn dial(&self, _: &NodeId) -> Result<DuplexStream, TransportError> {
        let (near, mut far) = duplex(BUFFER);
        tokio::spawn(async move {
            let _hello = far.read(&mut [0; 4096]).await;
            let _sent = far.write_all(&[21, 3, 3, 0, 2, 2, 112]).await;
        });
        Ok(near)
    }
}

#[tokio::test(start_paused = true)]
async fn an_unknown_name_is_retried_until_the_hold_time_ends() {
    let connector = ChannelConnector::new(AlertDialer, &identity(CLIENT), digest(NODE), HOLD)
        .expect("connector");
    let started = tokio::time::Instant::now();
    let error = connector.connect().await.err();
    let offline = ChannelError::Transport(TransportError::NodeOffline);
    assert_eq!(error, Some(offline));
    assert!(started.elapsed() <= HOLD);
    assert!(started.elapsed() >= HOLD / 4);
}

#[tokio::test]
async fn a_recorded_session_cannot_be_replayed() {
    let (client, server) = sides((CHANNEL, CHANNEL), (NODE, CLIENT));
    let (near, relay_near) = duplex(BUFFER);
    let (relay_far, far) = duplex(BUFFER);
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let record = recorded.clone();
    let relaying = tokio::spawn(async move {
        let mut client_side = Recorder(relay_near, record);
        let mut server_side = relay_far;
        let _ended = copy_bidirectional(&mut client_side, &mut server_side).await;
    });
    let (near, far) = tokio::join!(client.connect(near), server.accept(far));
    let (mut near, mut far) = (near.expect("client"), far.expect("server"));
    near.write_all(b"open the application")
        .await
        .expect("write");
    near.shutdown().await.expect("shutdown");
    let mut request = Vec::new();
    far.read_to_end(&mut request).await.expect("read");
    assert_eq!(request, b"open the application");
    drop((near, far));
    relaying.await.expect("relay");

    let bytes = recorded.lock().expect("record").clone();
    assert!(bytes.len() > 1000);
    assert!(!bytes.windows(4).any(|window| window == b"open"));
    let (mut attacker, victim) = duplex(BUFFER);
    attacker.write_all(&bytes).await.expect("replay");
    assert_eq!(server.accept(victim).await.err(), Some(TlsError::Handshake));
}

struct Recorder(DuplexStream, Arc<Mutex<Vec<u8>>>);

impl tokio::io::AsyncRead for Recorder {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let polled = std::pin::Pin::new(&mut self.0).poll_read(context, buffer);
        let seen = &buffer.filled()[before..];
        self.1.lock().expect("record").extend_from_slice(seen);
        polled
    }
}

impl tokio::io::AsyncWrite for Recorder {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_shutdown(context)
    }
}
