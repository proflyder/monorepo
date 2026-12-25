use std::fmt;

use prometheus_client::encoding::text::encode;
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::registry::Registry;

type ResultLabel = [(&'static str, &'static str); 1];
type Results = Family<ResultLabel, Counter>;

const NODES: &str = "node";
const CLIENTS: &str = "client";

pub struct Metrics {
    registry: Registry,
    online: Gauge,
    registered: Gauge,
    streams: Gauge,
    refused_connections: Family<[(&'static str, &'static str); 2], Counter>,
    tunnels: Results,
    replaced: Counter,
    client_streams: Results,
    signals: Results,
}

impl fmt::Debug for Metrics {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Metrics").finish_non_exhaustive()
    }
}

impl Default for Metrics {
    fn default() -> Self {
        let mut metrics = Self {
            registry: Registry::with_prefix("hub_relay"),
            online: Gauge::default(),
            registered: Gauge::default(),
            streams: Gauge::default(),
            refused_connections: Family::default(),
            tunnels: Family::default(),
            replaced: Counter::default(),
            client_streams: Family::default(),
            signals: Family::default(),
        };
        metrics.register();
        metrics
    }
}

impl Metrics {
    fn register(&mut self) {
        let registry = &mut self.registry;
        registry.register("nodes_online", "Nodes with a tunnel", self.online.clone());
        registry.register(
            "nodes_registered",
            "Nodes in the registry",
            self.registered.clone(),
        );
        registry.register(
            "streams_active",
            "Open client streams",
            self.streams.clone(),
        );
        registry.register(
            "connections_refused",
            "Connections refused by the limits of a port",
            self.refused_connections.clone(),
        );
        registry.register(
            "tunnels",
            "Tunnel handshakes by result",
            self.tunnels.clone(),
        );
        registry.register(
            "tunnels_replaced",
            "Tunnels closed by a second connection with the same key",
            self.replaced.clone(),
        );
        registry.register(
            "client_streams",
            "Client connections by result",
            self.client_streams.clone(),
        );
        registry.register(
            "signals",
            "Signals of nodes by result",
            self.signals.clone(),
        );
    }

    pub fn node_refused(&self, reason: &'static str) {
        self.refused(NODES, reason);
    }

    pub fn client_refused(&self, reason: &'static str) {
        self.refused(CLIENTS, reason);
    }

    fn refused(&self, port: &'static str, reason: &'static str) {
        self.refused_connections
            .get_or_create(&[("port", port), ("reason", reason)])
            .inc();
    }

    pub fn tunnel(&self, result: &'static str) {
        self.tunnels.get_or_create(&[("result", result)]).inc();
    }

    pub fn tunnel_replaced(&self) {
        self.replaced.inc();
    }

    #[must_use]
    pub fn replacements(&self) -> u64 {
        self.replaced.get()
    }

    pub fn client_stream(&self, result: &'static str) {
        self.client_streams
            .get_or_create(&[("result", result)])
            .inc();
    }

    pub fn signal(&self, result: &'static str) {
        self.signals.get_or_create(&[("result", result)]).inc();
    }

    pub fn registered(&self, nodes: usize) {
        self.registered.set(saturating(nodes));
    }

    pub fn render(&self, online: usize, streams: usize) -> Result<String, fmt::Error> {
        self.online.set(saturating(online));
        self.streams.set(saturating(streams));
        let mut text = String::new();
        encode(&mut text, &self.registry)?;
        Ok(text)
    }
}

fn saturating(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
