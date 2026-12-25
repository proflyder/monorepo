use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hub_identity::signer::Signer;
use hub_protocol::port::SignalSink;
use hub_transport::tls::{AnyKey, IdentityError, TUNNEL, TlsIdentity, TlsServer};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::admission::Admission;
use crate::clients::ClientPort;
use crate::gate::{Gate, GateLimits, Refused};
use crate::metrics::Metrics;
use crate::nodes::NodePort;
use crate::router::Router;
use crate::signals::SignalBudget;
use crate::store::Store;

const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug)]
pub struct RelayLimits {
    pub nodes: u32,
    pub streams: u32,
    pub streams_per_node: u32,
    pub tunnels: GateLimits,
    pub clients: GateLimits,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            nodes: 64,
            streams: 256,
            streams_per_node: 64,
            tunnels: GateLimits {
                pending: 32,
                pending_per_address: 8,
                failures_per_minute: Some(5),
            },
            clients: GateLimits {
                pending: 64,
                pending_per_address: 32,
                failures_per_minute: None,
            },
        }
    }
}

pub struct Relay<S> {
    nodes: Arc<NodePort<S>>,
    clients: Arc<ClientPort>,
    node_gate: Gate,
    client_gate: Gate,
    router: Arc<Router>,
    metrics: Arc<Metrics>,
    accepting: CancellationToken,
    connections: CancellationToken,
    tasks: TaskTracker,
}

impl<S: SignalSink> Relay<S> {
    pub fn new<K: Signer>(
        key: Arc<K>,
        store: Arc<Store>,
        sink: S,
        limits: RelayLimits,
        metrics: Arc<Metrics>,
    ) -> Result<Self, IdentityError> {
        let router = Arc::new(Router::new(limits.streams, limits.streams_per_node));
        let nodes = NodePort {
            tls: TlsServer::new(TUNNEL, &TlsIdentity::new(key)?, Arc::new(AnyKey))?,
            admission: Admission::new(store.clone(), limits.nodes),
            store,
            router: router.clone(),
            metrics: metrics.clone(),
            budget: SignalBudget::default(),
            sink,
            streams_per_node: limits.streams_per_node,
        };
        let clients = ClientPort {
            router: router.clone(),
            metrics: metrics.clone(),
        };
        Ok(Self {
            nodes: Arc::new(nodes),
            clients: Arc::new(clients),
            node_gate: Gate::new(limits.tunnels),
            client_gate: Gate::new(limits.clients),
            router,
            metrics,
            accepting: CancellationToken::new(),
            connections: CancellationToken::new(),
            tasks: TaskTracker::new(),
        })
    }

    pub fn start(&self, nodes: TcpListener, clients: TcpListener) {
        let port = self.nodes.clone();
        self.spawn(async move { port.reconcile().await });
        self.listen(nodes, {
            let (port, gate, metrics) = (
                self.nodes.clone(),
                self.node_gate.clone(),
                self.metrics.clone(),
            );
            move |stream, address: SocketAddr| {
                let pass = gate
                    .enter(address.ip())
                    .inspect_err(|refused| metrics.node_refused(reason(*refused)))
                    .ok()?;
                let port = port.clone();
                Some(async move { port.serve(stream, pass).await })
            }
        });
        self.listen(clients, {
            let (port, gate, metrics) = (
                self.clients.clone(),
                self.client_gate.clone(),
                self.metrics.clone(),
            );
            move |stream, address: SocketAddr| {
                let pass = gate
                    .enter(address.ip())
                    .inspect_err(|refused| metrics.client_refused(reason(*refused)))
                    .ok()?;
                let port = port.clone();
                Some(async move { port.serve(stream, pass).await })
            }
        });
    }

    #[must_use]
    pub const fn router(&self) -> &Arc<Router> {
        &self.router
    }

    #[must_use]
    pub fn is_accepting(&self) -> bool {
        !self.accepting.is_cancelled()
    }

    pub async fn shutdown(&self, grace: Duration) {
        self.accepting.cancel();
        self.router.drain(grace).await;
        self.connections.cancel();
        self.tasks.close();
        if tokio::time::timeout(CLOSE_TIMEOUT, self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!("connections did not close in time");
        }
    }

    fn listen<F, C>(&self, listener: TcpListener, admit: F)
    where
        F: Fn(TcpStream, SocketAddr) -> Option<C> + Send + 'static,
        C: Future<Output = ()> + Send + 'static,
    {
        let accepting = self.accepting.clone();
        let connections = self.connections.clone();
        let tasks = self.tasks.clone();
        self.tasks.spawn(async move {
            loop {
                let accepted = tokio::select! {
                    accepted = listener.accept() => accepted,
                    () = accepting.cancelled() => return,
                };
                match accepted {
                    Ok((stream, address)) => {
                        if let Some(connection) = admit(stream, address) {
                            let closing = connections.clone().cancelled_owned();
                            tasks.spawn(async move {
                                tokio::select! {
                                    () = connection => {}
                                    () = closing => {}
                                }
                            });
                        }
                    }
                    Err(error) => {
                        tracing::warn!(kind = ?error.kind(), "accept failed");
                        tokio::time::sleep(ACCEPT_PAUSE).await;
                    }
                }
            }
        });
    }

    fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let closing = self.connections.clone().cancelled_owned();
        self.tasks.spawn(async move {
            tokio::select! {
                () = task => {}
                () = closing => {}
            }
        });
    }
}

impl<S> Drop for Relay<S> {
    fn drop(&mut self) {
        self.accepting.cancel();
        self.connections.cancel();
    }
}

const fn reason(refused: Refused) -> &'static str {
    match refused {
        Refused::Full => "full",
        Refused::AddressFull => "address_full",
        Refused::Blocked => "blocked",
    }
}
