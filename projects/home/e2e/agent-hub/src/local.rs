use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_connector::agent::Agent;
use hub_connector::channels::{Channels, Endpoint, TcpDialers};
use hub_connector::forward::{Forwarder, LoopbackBinder, Observer, Refusal, Route};
use hub_connector::registry::{Alias, AppRoute, Node, Registry};
use hub_connector::{Owner, OwnerCheck};
use hub_protocol::key::{AppId, KeyDigest};
use hub_testing::{FixedOwner, signer};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;

use crate::client::{APP, Device, is_cut};
use crate::{PATIENCE, eventually, free_port};

const HOLD: Duration = Duration::from_secs(8);
const NODE_HOST: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
const NEXT_HOST: u16 = 100;

struct OneHost;

impl LoopbackBinder for OneHost {
    fn bind(&self, address: SocketAddrV4) -> io::Result<std::net::TcpListener> {
        std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, address.port()))
    }
}

#[derive(Default)]
struct Refusals(Mutex<Vec<Refusal>>);

impl Observer for Refusals {
    fn refused(&self, _: &Route, refusal: Refusal) {
        self.0.lock().expect("refusals").push(refusal);
    }
}

pub struct Connector {
    agent: Agent<TcpDialers>,
    port: u16,
    refusals: Arc<Refusals>,
}

impl Connector {
    pub async fn start(device: &Device, node: KeyDigest, relay: String, owner: Owner) -> Self {
        let channels = Channels::new(TcpDialers, signer(device.seed), HOLD).expect("channels");
        let refusals = Arc::new(Refusals::default());
        let owner: Arc<dyn OwnerCheck> = Arc::new(FixedOwner(owner));
        let forwarder = Forwarder::new(
            Arc::new(channels),
            owner,
            Arc::new(OneHost),
            refusals.clone(),
        );
        let port = free_port();
        let entry = Node {
            alias: Alias::parse("lab").expect("alias"),
            endpoint: Endpoint {
                node_key: node,
                relay_address: relay,
            },
            host: NODE_HOST,
            apps: vec![AppRoute {
                app: AppId::parse(APP).expect("app"),
                port,
            }],
        };
        let agent = Agent::new(forwarder);
        let registry = Registry::from_nodes(vec![entry], NEXT_HOST).expect("registry");
        agent.apply(&registry).await;
        assert_eq!(agent.states()[0].problem, None);
        Self {
            agent,
            port,
            refusals,
        }
    }

    pub async fn connect(&self) -> io::Result<TcpStream> {
        TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await
    }

    pub async fn refuses(&self, bytes: &[u8]) -> bool {
        let Ok(mut stream) = self.connect().await else {
            return true;
        };
        let _refused = stream.write_all(bytes).await;
        is_cut(&mut stream).await
    }

    #[must_use]
    pub fn last_refusal(&self) -> Option<Refusal> {
        self.refusals.0.lock().expect("refusals").last().copied()
    }

    pub async fn refusal(&self) -> Refusal {
        let mut first = None;
        eventually("a refusal", PATIENCE, async || {
            first = self.last_refusal();
            first.is_some()
        })
        .await;
        first.expect("a refusal")
    }

    pub async fn stop(self) {
        self.agent.stop().await;
    }
}
