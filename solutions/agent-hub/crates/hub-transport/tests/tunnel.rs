use std::sync::Arc;
use std::time::Duration;

use buffa::MessageField;
use hub_identity::signer::Signer as _;
use hub_protocol::common::{SignalAck, VersionRange};
use hub_protocol::contract::TUNNEL_VERSIONS;
use hub_protocol::key::NodeId;
use hub_protocol::tunnel::node_frame::Body as NodeBody;
use hub_protocol::tunnel::relay_frame::Body as RelayBody;
use hub_protocol::tunnel::{
    Drain, Error, ErrorCode, NodeFrame, NodeHello, Ready, RelayFrame, RelayHello,
};
use hub_testing::{ManualClock, signal, signer};
use hub_transport::framed::Framed;
use hub_transport::join_token::JoinToken;
use hub_transport::link::{LinkStream, RelayLink};
use hub_transport::tls::{AnyKey, Secured, TUNNEL, TlsIdentity, TlsServer};
use hub_transport::tunnel::{RelayTunnel, TunnelConfig, TunnelStatus};
use hub_transport::{TransportError, Tunnel as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const NODE: u8 = 1;
const TUNNEL_KEY: u8 = 2;
const RELAY: u8 = 3;
const IMPOSTOR: u8 = 4;
const PATIENCE: Duration = Duration::from_secs(5);

struct ScriptedRelay {
    listener: TcpListener,
    tls: TlsServer,
}

struct Connected {
    link: RelayLink,
    control: Framed<LinkStream>,
    exporter: [u8; 32],
}

impl ScriptedRelay {
    async fn start(seed: u8) -> Self {
        let identity = TlsIdentity::new(Arc::new(signer(seed))).expect("identity");
        Self {
            listener: TcpListener::bind("127.0.0.1:0").await.expect("bind"),
            tls: TlsServer::new(TUNNEL, &identity, Arc::new(AnyKey)).expect("server"),
        }
    }

    fn tunnel(&self, join: Option<JoinToken>, clock: Arc<ManualClock>) -> RelayTunnel {
        let config = TunnelConfig {
            relay_address: self.listener.local_addr().expect("address").to_string(),
            relay_key: signer(RELAY).public_key().digest(),
            join,
            max_streams: 4,
        };
        let (node, tunnel) = (Arc::new(signer(NODE)), Arc::new(signer(TUNNEL_KEY)));
        RelayTunnel::start(config, node, tunnel, clock).expect("tunnel")
    }

    async fn accept(&self) -> Connected {
        let (stream, _) = timeout(PATIENCE, self.listener.accept())
            .await
            .expect("a connection in time")
            .expect("accept");
        let secured: Secured<TcpStream> = self.tls.accept(stream).await.expect("handshake");
        let exporter = *secured.exporter();
        assert_eq!(secured.peer_key(), signer(TUNNEL_KEY).public_key());
        let (link, control) = RelayLink::open(secured).await.expect("link");
        Connected {
            link,
            control: Framed::new(control),
            exporter,
        }
    }
}

impl Connected {
    async fn send(&mut self, body: impl Into<RelayBody>) {
        let frame = RelayFrame {
            body: Some(body.into()),
            ..RelayFrame::default()
        };
        self.control.write(&frame).await.expect("write");
    }

    async fn greet(&mut self, versions: VersionRange) -> NodeBody {
        self.send(RelayHello {
            versions: MessageField::some(versions),
            ..RelayHello::default()
        })
        .await;
        let frame: NodeFrame = self.control.read().await.expect("answer");
        frame.body.expect("body")
    }

    async fn ready(&mut self) -> NodeHello {
        let NodeBody::Hello(hello) = self.greet(TUNNEL_VERSIONS.into()).await else {
            panic!("a hello is expected");
        };
        self.send(Ready {
            version: 1,
            max_streams: 4,
            ..Ready::default()
        })
        .await;
        *hello
    }
}

async fn wait_for(tunnel: &RelayTunnel, wanted: TunnelStatus) {
    let mut status = tunnel.status();
    let reached = status.wait_for(|status| *status == wanted);
    timeout(PATIENCE, reached)
        .await
        .expect("status in time")
        .expect("status");
}

#[tokio::test]
async fn the_token_is_sent_until_the_relay_is_ready_and_never_again() {
    let relay = ScriptedRelay::start(RELAY).await;
    let token = JoinToken::generate();
    let clock = Arc::new(ManualClock::default());
    let tunnel = relay.tunnel(Some(token.clone()), clock);
    drop(relay.accept().await);
    let mut connected = relay.accept().await;
    let hello = connected.ready().await;
    let proof = hello.join.as_option().expect("proof");
    let tunnel_key = signer(TUNNEL_KEY).public_key().digest();
    let verified = hub_identity::join::verify(proof, tunnel_key, &connected.exporter);
    let node = NodeId::from(signer(NODE).public_key().digest());
    assert_eq!(verified.expect("proof").node, node);
    assert_eq!(hello.node_id, node.as_str());
    wait_for(&tunnel, TunnelStatus::Online).await;
    drop(connected);
    let hello = relay.accept().await.ready().await;
    assert!(hello.join.as_option().is_none());
}

#[tokio::test]
async fn a_relay_with_another_key_gets_no_hello() {
    let relay = ScriptedRelay::start(IMPOSTOR).await;
    let _tunnel = relay.tunnel(
        Some(JoinToken::generate()),
        Arc::new(ManualClock::default()),
    );
    let (stream, _) = relay.listener.accept().await.expect("accept");
    assert!(relay.tls.accept(stream).await.is_err());
    let retry = timeout(Duration::from_secs(1), relay.listener.accept()).await;
    assert!(retry.is_err(), "a wrong key is not retried quickly");
}

#[tokio::test]
async fn a_relay_without_a_common_version_is_told_the_range() {
    let relay = ScriptedRelay::start(RELAY).await;
    let tunnel = relay.tunnel(None, Arc::new(ManualClock::default()));
    let mut connected = relay.accept().await;
    let foreign = VersionRange {
        min: 7,
        max: 8,
        ..VersionRange::default()
    };
    let NodeBody::Error(error) = connected.greet(foreign).await else {
        panic!("an error is expected");
    };
    assert_eq!(error.supported.as_option(), Some(&TUNNEL_VERSIONS.into()));
    let refused = TunnelStatus::Refused(ErrorCode::ERROR_CODE_VERSION_UNSUPPORTED);
    wait_for(&tunnel, refused).await;
}

#[tokio::test]
async fn a_sleep_and_a_network_change_force_a_new_connection() {
    let relay = ScriptedRelay::start(RELAY).await;
    let clock = Arc::new(ManualClock::default());
    let tunnel = relay.tunnel(None, clock.clone());
    let mut first = relay.accept().await;
    first.ready().await;
    wait_for(&tunnel, TunnelStatus::Online).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    clock.advance(Duration::from_secs(3600));
    let mut second = relay.accept().await;
    second.ready().await;
    timeout(PATIENCE, first.link.closed())
        .await
        .expect("closed");
    wait_for(&tunnel, TunnelStatus::Online).await;
    tunnel.network_changed();
    relay.accept().await.ready().await;
}

#[tokio::test]
async fn a_draining_relay_keeps_its_streams_while_the_node_dials_again() {
    let relay = ScriptedRelay::start(RELAY).await;
    let tunnel = relay.tunnel(None, Arc::new(ManualClock::default()));
    let mut old = relay.accept().await;
    old.ready().await;
    let (stream, accepted) = tokio::join!(old.link.stream(), tunnel.accept());
    let (mut near, mut far) = (stream.expect("near"), accepted.expect("far"));
    old.send(Drain {
        grace_s: 30,
        ..Drain::default()
    })
    .await;
    let mut new = relay.accept().await;
    new.ready().await;
    tokio::io::AsyncWriteExt::write_all(&mut near, b"x")
        .await
        .expect("write");
    let byte = tokio::io::AsyncReadExt::read_u8(&mut far).await;
    assert_eq!(byte.expect("read"), b'x');
    assert!(old.link.stream().await.is_err());
}

#[tokio::test]
async fn a_signal_waits_for_its_acknowledgement() {
    let relay = ScriptedRelay::start(RELAY).await;
    let tunnel = Arc::new(relay.tunnel(None, Arc::new(ManualClock::default())));
    let node = NodeId::from(signer(NODE).public_key().digest());
    let early = tunnel.send_signal(signal(&node)).await;
    assert_eq!(early, Err(TransportError::Unreachable));
    let mut connected = relay.accept().await;
    connected.ready().await;
    wait_for(&tunnel, TunnelStatus::Online).await;
    let sender = tunnel.clone();
    let sent = signal(&node);
    let sending = tokio::spawn(async move { sender.send_signal(sent).await });
    let frame: NodeFrame = connected.control.read().await.expect("frame");
    let Some(NodeBody::Signal(received)) = frame.body else {
        panic!("a signal is expected");
    };
    assert!(!sending.is_finished());
    connected
        .send(SignalAck {
            signal_id: received.signal_id.clone(),
            ..SignalAck::default()
        })
        .await;
    assert_eq!(sending.await.expect("task"), Ok(()));
}

#[tokio::test]
async fn a_replaced_tunnel_does_not_fight_back() {
    let relay = ScriptedRelay::start(RELAY).await;
    let tunnel = relay.tunnel(None, Arc::new(ManualClock::default()));
    let mut connected = relay.accept().await;
    connected.ready().await;
    let code = ErrorCode::ERROR_CODE_REPLACED;
    connected
        .send(Error {
            code: code.into(),
            ..Error::default()
        })
        .await;
    wait_for(&tunnel, TunnelStatus::Refused(code)).await;
    let retry = timeout(Duration::from_secs(1), relay.listener.accept()).await;
    assert!(retry.is_err());
}
