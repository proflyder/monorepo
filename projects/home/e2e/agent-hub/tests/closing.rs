use std::time::Duration;

use agent_hub_e2e::app::{Manner, RecordingApp};
use agent_hub_e2e::client::{APP, echo, is_cut, laptop, phone};
use agent_hub_e2e::node::{NodeClock, TestNode};
use agent_hub_e2e::relay::RelayProcess;
use agent_hub_e2e::{CLOSING_LIMIT, HOUR};
use hub_guard::control::Command;
use tokio::io::AsyncWriteExt as _;
use tokio::time::Instant;

const SHORT: u32 = 3;
const PAST_SHORT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Expiry,
    Close,
    Revoke,
    Lock,
    RevokeAll,
}

impl Ending {
    const fn ends_every_client(self) -> bool {
        matches!(self, Self::Lock | Self::RevokeAll)
    }

    async fn cause(self, node: &TestNode) {
        let client = phone().id().to_string();
        let command = match self {
            Self::Expiry => return node.clock.advance(PAST_SHORT),
            Self::Close => Command::CloseGrant {
                client,
                app: APP.to_owned(),
            },
            Self::Revoke => Command::Revoke { client },
            Self::Lock => Command::Lock,
            Self::RevokeAll => Command::RevokeAll,
        };
        node.command(command).await;
    }
}

async fn node_with(manner: Manner, relay: &RelayProcess) -> TestNode {
    let app = RecordingApp::start(manner).await;
    TestNode::join(relay, app, NodeClock::manual()).await
}

async fn closes_behind_a_frozen_relay(ending: Ending) {
    let relay = RelayProcess::start().await;
    let node = node_with(Manner::Echo, &relay).await;
    let mut owner = node.enrol(&phone()).await;
    let mut second = node.enrol(&laptop()).await;
    second.approve(&laptop(), laptop().opening(HOUR)).await;
    owner.approve(&phone(), phone().opening(SHORT)).await;
    let mut kept = node.dial(&laptop()).await.open(APP).await;
    let mut ended = node.dial(&phone()).await.open(APP).await;
    echo(&mut kept, b"kept").await;
    echo(&mut ended, b"ended").await;

    let left = if ending.ends_every_client() { 0 } else { 1 };
    relay.freeze();
    let started = Instant::now();
    ending.cause(&node).await;
    let seen = node.app.until("streams close", |seen| seen.open <= left);
    let seen = seen.await;
    assert!(started.elapsed() < CLOSING_LIMIT, "{ending:?}");
    assert_eq!(seen.open, left, "{ending:?}");
    relay.thaw();
    assert!(is_cut(&mut ended).await, "{ending:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_close_in_time_while_the_relay_stands_still() {
    tokio::join!(
        closes_behind_a_frozen_relay(Ending::Expiry),
        closes_behind_a_frozen_relay(Ending::Close),
        closes_behind_a_frozen_relay(Ending::Revoke),
        closes_behind_a_frozen_relay(Ending::Lock),
        closes_behind_a_frozen_relay(Ending::RevokeAll),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_never_reads_cannot_hold_a_stream_open() {
    for ending in [Ending::Expiry, Ending::Lock] {
        let relay = RelayProcess::start().await;
        let node = node_with(Manner::Flood, &relay).await;
        let mut owner = node.enrol(&phone()).await;
        owner.approve(&phone(), phone().opening(SHORT)).await;
        let stream = node.dial(&phone()).await.open(APP).await;
        node.app.until("a stream", |seen| seen.open == 1).await;
        node.app.until_stalled().await;
        let started = Instant::now();
        ending.cause(&node).await;
        node.app.until("it closes", |seen| seen.open == 0).await;
        assert!(started.elapsed() < CLOSING_LIMIT, "{ending:?}");
        drop(stream);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_slept_past_the_deadline_passes_no_byte() {
    let relay = RelayProcess::start().await;
    for _ in 0..5 {
        let node = node_with(Manner::Echo, &relay).await;
        let mut owner = node.enrol(&phone()).await;
        owner.approve(&phone(), phone().opening(HOUR)).await;
        let mut stream = node.dial(&phone()).await.open(APP).await;
        echo(&mut stream, b"before").await;
        node.clock.advance(Duration::from_secs(9 * 3600));
        let _cut = stream.write_all(b"after").await;
        let _cut = stream.flush().await;
        assert!(is_cut(&mut stream).await);
        let seen = node.app.until("it closes", |seen| seen.open == 0).await;
        assert_eq!(seen.received, b"before");
    }
}
