use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use hub_protocol::contract::TUNNEL_VERSIONS;
use hub_protocol::key::NodeId;
use hub_protocol::tunnel::{NodeFrame, Ready, RelayFrame, RelayHello, node_frame, relay_frame};
use hub_testing::signer;
use hub_transport::framed::Framed;
use hub_transport::join_token::JoinToken;
use hub_transport::link::{LinkStream, RelayLink};
use hub_transport::tls::{AnyKey, TUNNEL, TlsIdentity, TlsServer};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::app::RecordingApp;
use crate::node::{Addresses, NodeClock, NodeSetup, TestNode};
use crate::relay::RELAY_SEED;
use crate::{PATIENCE, contains, eventually};

const HEADER_BYTES: usize = 5;
const APPLICATION_DATA: u8 = 23;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToNode,
    ToClient,
}

#[derive(Clone, Debug)]
pub enum Attack {
    Flip { position: usize },
    Drop,
    Duplicate,
    Swap,
    Insert(Vec<u8>),
    Shorten,
    Cut,
}

#[derive(Default)]
struct State {
    nodes: HashMap<NodeId, Arc<RelayLink>>,
    detours: HashMap<NodeId, NodeId>,
    changed_hello_byte: Option<usize>,
    armed: Option<(Direction, Attack)>,
    records: Vec<(Direction, Vec<u8>)>,
}

struct Shared {
    tls: TlsServer,
    state: Mutex<State>,
}

pub struct HostileRelay {
    pub addresses: Addresses,
    shared: Arc<Shared>,
    _running: DropGuard,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("state")
    }

    async fn serve_node(self: Arc<Self>, stream: TcpStream) -> Option<()> {
        let secured = self.tls.accept(stream).await.ok()?;
        let (link, control) = RelayLink::open(secured).await.ok()?;
        let mut control = Framed::new(control);
        let hello = RelayHello {
            versions: hub_protocol::common::VersionRange::from(TUNNEL_VERSIONS).into(),
            ..RelayHello::default()
        };
        control.write(&relay_message(hello)).await.ok()?;
        let answer: NodeFrame = control.read().await.ok()?;
        let Some(node_frame::Body::Hello(hello)) = answer.body else {
            return None;
        };
        let ready = Ready {
            version: 1,
            max_streams: 64,
            ..Ready::default()
        };
        control.write(&relay_message(ready)).await.ok()?;
        let node: NodeId = NodeId::parse(&hello.node_id).ok()?;
        self.state().nodes.insert(node, Arc::new(link));
        while control.read::<NodeFrame>().await.is_ok() {}
        Some(())
    }

    fn route(&self, first_record: &[u8]) -> Option<Arc<RelayLink>> {
        let state = self.state();
        let named = state
            .nodes
            .keys()
            .find(|node| contains(first_record, node.server_name().as_bytes()))?;
        let chosen = state.detours.get(named).unwrap_or(named);
        state.nodes.get(chosen).cloned()
    }

    async fn serve_client(self: Arc<Self>, mut client: TcpStream) -> Option<()> {
        let mut first = record(&mut client).await.ok()?;
        let link = self.route(&first)?;
        if let Some(position) = self.state().changed_hello_byte {
            first[position] ^= 0x01;
        }
        let mut node = link.stream().await.ok()?;
        self.state()
            .records
            .push((Direction::ToNode, first.clone()));
        node.write_all(&first).await.ok()?;
        node.flush().await.ok()?;
        let (from_node, to_node) = tokio::io::split(node);
        let (from_client, to_client) = client.into_split();
        tokio::select! {
            _ = self.pump(Direction::ToNode, from_client, to_node) => {}
            _ = self.pump(Direction::ToClient, from_node, to_client) => {}
        }
        Some(())
    }

    async fn pump(
        &self,
        direction: Direction,
        mut from: impl AsyncRead + Unpin,
        mut to: impl AsyncWrite + Unpin,
    ) -> io::Result<()> {
        let mut held = None;
        loop {
            let record = record(&mut from).await?;
            let attack = self.note(direction, &record);
            let mut output = match attack {
                None => record,
                Some(Attack::Swap) => {
                    held = Some(record);
                    continue;
                }
                Some(Attack::Cut) => return Ok(()),
                Some(attack) => altered(attack, record),
            };
            output.extend(held.take().unwrap_or_default());
            to.write_all(&output).await?;
            to.flush().await?;
        }
    }

    fn note(&self, direction: Direction, record: &[u8]) -> Option<Attack> {
        let mut state = self.state();
        state.records.push((direction, record.to_vec()));
        let armed = |(armed, _): &mut (Direction, Attack)| {
            *armed == direction && record[0] == APPLICATION_DATA
        };
        state.armed.take_if(armed).map(|(_, attack)| attack)
    }
}

fn relay_message(body: impl Into<relay_frame::Body>) -> RelayFrame {
    RelayFrame {
        body: Some(body.into()),
        ..RelayFrame::default()
    }
}

fn altered(attack: Attack, mut record: Vec<u8>) -> Vec<u8> {
    match attack {
        Attack::Flip { position } => {
            let position = position.min(record.len() - 1);
            record[position] ^= 0x01;
        }
        Attack::Drop => record.clear(),
        Attack::Duplicate => record.extend_from_within(..),
        Attack::Insert(bytes) => record.splice(..0, bytes).for_each(drop),
        Attack::Shorten => {
            record.pop();
            let length = u16::try_from(record.len() - HEADER_BYTES).expect("a record");
            record[3..HEADER_BYTES].copy_from_slice(&length.to_be_bytes());
        }
        Attack::Swap | Attack::Cut => {}
    }
    record
}

async fn record(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut record = vec![0; HEADER_BYTES];
    from.read_exact(&mut record).await?;
    let length = usize::from(u16::from_be_bytes([record[3], record[4]]));
    record.resize(HEADER_BYTES + length, 0);
    from.read_exact(&mut record[HEADER_BYTES..]).await?;
    Ok(record)
}

impl HostileRelay {
    pub async fn start() -> Self {
        let identity = TlsIdentity::new(Arc::new(signer(RELAY_SEED))).expect("identity");
        let shared = Arc::new(Shared {
            tls: TlsServer::new(TUNNEL, &identity, Arc::new(AnyKey)).expect("server"),
            state: Mutex::default(),
        });
        let stopping = CancellationToken::new();
        let nodes = accept(&stopping, shared.clone(), Shared::serve_node).await;
        let clients = accept(&stopping, shared.clone(), Shared::serve_client).await;
        Self {
            addresses: Addresses { nodes, clients },
            shared,
            _running: stopping.drop_guard(),
        }
    }

    pub async fn node(&self, app: RecordingApp, clock: NodeClock) -> TestNode {
        let setup = NodeSetup {
            relay: self.addresses,
            token: JoinToken::generate(),
            clock,
            adapter_user_offset: 0,
        };
        let node = TestNode::start(setup, app).await;
        let id = node.id();
        eventually("the node dials in", PATIENCE, async || {
            self.shared.state().nodes.contains_key(&id)
        })
        .await;
        node
    }

    pub async fn stream(&self, node: &TestNode) -> LinkStream {
        let link = self.shared.state().nodes[&node.id()].clone();
        link.stream().await.expect("stream")
    }

    pub fn detour(&self, from: &TestNode, to: &TestNode) {
        self.shared.state().detours.insert(from.id(), to.id());
    }

    pub fn change_hello(&self, position: usize) {
        self.shared.state().changed_hello_byte = Some(position);
    }

    pub fn keep_hello(&self) {
        self.shared.state().changed_hello_byte = None;
    }

    pub fn arm(&self, direction: Direction, attack: Attack) {
        self.shared.state().armed = Some((direction, attack));
    }

    #[must_use]
    pub fn is_armed(&self) -> bool {
        self.shared.state().armed.is_some()
    }

    #[must_use]
    pub fn captured(&self, direction: Direction) -> Vec<Vec<u8>> {
        let records = self.shared.state().records.clone();
        let wanted = records.into_iter().filter(|(way, _)| *way == direction);
        wanted.map(|(_, record)| record).collect()
    }

    pub fn forget(&self) {
        self.shared.state().records.clear();
    }
}

async fn accept<F>(
    stopping: &CancellationToken,
    shared: Arc<Shared>,
    serve: impl Fn(Arc<Shared>, TcpStream) -> F + Send + 'static,
) -> SocketAddr
where
    F: Future<Output = Option<()>> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("port");
    let address = listener.local_addr().expect("address");
    let token = stopping.clone();
    tokio::spawn(stopping.clone().run_until_cancelled_owned(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let serving = serve(shared.clone(), stream);
            tokio::spawn(token.clone().run_until_cancelled_owned(serving));
        }
    }));
    address
}
