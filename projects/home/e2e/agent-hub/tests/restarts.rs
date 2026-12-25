use std::time::Duration;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{Device, echo, is_cut, phone};
use agent_hub_e2e::local::Connector;
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{HOUR, eventually};
use hub_connector::Owner;
use hub_connector::forward::Refusal;
use hub_connector::session::CallError;
use hub_guard::platform::SystemClock;
use hub_protocol::channel::DenyCode;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;

const RECOVERY: Duration = Duration::from_secs(10);
const ONE_ATTEMPT: Duration = Duration::from_secs(9);

struct Lab {
    relay: RelayProcess,
    node: TestNode,
    connector: Connector,
}

async fn connector(relay: &RelayProcess, node: &TestNode) -> Connector {
    let address = relay.ports.clients.to_string();
    Connector::start(&phone(), node.key, address, Owner::AllowedApp).await
}

async fn allow(node: &TestNode, device: &Device) {
    let mut channel = node.dial(device).await;
    channel.approve(device, device.opening(HOUR)).await;
}

impl Lab {
    async fn start() -> (Self, TcpStream) {
        let relay = RelayProcess::start().await;
        let app = RecordingApp::start(Manner::Echo).await;
        let clock = NodeClock::System(SystemClock);
        let node = TestNode::join(&relay, app, clock).await;
        node.enrol(&phone()).await;
        allow(&node, &phone()).await;
        let connector = connector(&relay, &node).await;
        let mut stream = connector.connect().await.expect("port");
        echo(&mut stream, b"before").await;
        let lab = Self {
            relay,
            node,
            connector,
        };
        (lab, stream)
    }

    async fn answers(&self) -> bool {
        let exchange = async {
            let mut stream = self.connector.connect().await?;
            stream.write_all(b"ping").await?;
            stream.read_exact(&mut [0; 4]).await
        };
        matches!(timeout(ONE_ATTEMPT, exchange).await, Ok(Ok(_)))
    }

    async fn recovers(&self) {
        eventually("the app answers again", RECOVERY, async || {
            self.answers().await
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_relay_comes_back_without_new_pairing_or_approval() {
    let (mut lab, mut stream) = Lab::start().await;
    lab.relay.kill().await;
    assert!(is_cut(&mut stream).await);
    let closed = lab.node.app.until("it closes", |seen| seen.open == 0);
    closed.await;
    lab.relay.run_again().await;
    lab.recovers().await;
    assert_eq!(lab.node.open_grants().await, 1);
    lab.relay.stop().await;
    lab.relay.run_again().await;
    lab.recovers().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_guard_keeps_clients_and_forgets_grants() {
    for crash in [false, true] {
        let (mut lab, mut stream) = Lab::start().await;
        let clients = lab.node.clients().await;
        if crash {
            lab.node.crash().await;
        } else {
            lab.node.stop().await;
        }
        assert!(is_cut(&mut stream).await);
        lab.node.run().await.expect("the guard starts again");
        assert_eq!(lab.node.clients().await, clients);
        assert_eq!(lab.node.open_grants().await, 0);

        let refused = Refusal::Node(CallError::Denied(DenyCode::DENY_CODE_NO_GRANT));
        eventually("the guard asks for an approval", RECOVERY, async || {
            lab.connector.refuses(b"early").await && lab.connector.last_refusal() == Some(refused)
        })
        .await;
        assert_eq!(lab.node.app.seen().received, b"before");
        allow(&lab.node, &phone()).await;
        lab.recovers().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_app_is_reached_under_the_same_grant() {
    let (mut lab, mut stream) = Lab::start().await;
    lab.node.app.stop();
    assert!(is_cut(&mut stream).await);
    assert!(!lab.answers().await);
    lab.node.app.run().await;
    lab.recovers().await;
    assert_eq!(lab.node.open_grants().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_connector_needs_nothing_new() {
    let (lab, mut stream) = Lab::start().await;
    let Lab {
        relay,
        node,
        connector: old,
    } = lab;
    old.stop().await;
    assert!(is_cut(&mut stream).await);
    node.app.until("it closes", |seen| seen.open == 0).await;
    let connector = connector(&relay, &node).await;
    let lab = Lab {
        relay,
        node,
        connector,
    };
    lab.recovers().await;
}
