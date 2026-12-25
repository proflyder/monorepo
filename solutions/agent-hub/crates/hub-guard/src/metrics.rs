use std::sync::Mutex;

use buffa::Enumeration as _;
use hub_protocol::channel::{AuditAction, DenyCode};
use prometheus_client::encoding::text::encode;
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::registry::Registry;

use crate::lock;

type Labels = Vec<(&'static str, String)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Handshake,
    Limit,
    NotEnrolled,
    Protocol,
}

impl Refused {
    const fn label(self) -> &'static str {
        match self {
            Self::Handshake => "handshake",
            Self::Limit => "limit",
            Self::NotEnrolled => "not_enrolled",
            Self::Protocol => "protocol",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Levels {
    pub grants: usize,
    pub streams: usize,
    pub connections: usize,
    pub clients: usize,
    pub locked: bool,
    pub config_valid: bool,
    pub audit_writable: bool,
}

#[derive(Debug, Default)]
struct Gauges {
    grants: Gauge,
    streams: Gauge,
    connections: Gauge,
    clients: Gauge,
    locked: Gauge,
    config_valid: Gauge,
    audit_writable: Gauge,
    relay_connected: Gauge,
}

#[derive(Debug)]
pub struct Metrics {
    registry: Mutex<Registry>,
    decisions: Family<Labels, Counter>,
    refused: Family<Labels, Counter>,
    signals: Family<Labels, Counter>,
    audit_failures: Counter,
    gauges: Gauges,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl Metrics {
    #[must_use]
    pub fn new() -> Self {
        let metrics = Self {
            registry: Mutex::new(Registry::default()),
            decisions: Family::default(),
            refused: Family::default(),
            signals: Family::default(),
            audit_failures: Counter::default(),
            gauges: Gauges::default(),
        };
        metrics.register();
        metrics
    }

    fn register(&self) {
        let mut registry = lock(&self.registry);
        registry.register(
            "hub_guard_decisions",
            "Access decisions by action and result",
            self.decisions.clone(),
        );
        registry.register(
            "hub_guard_refused_connections",
            "Connections and requests refused before a decision",
            self.refused.clone(),
        );
        registry.register(
            "hub_guard_signals",
            "Signals of adapters by result",
            self.signals.clone(),
        );
        registry.register(
            "hub_guard_audit_failures",
            "Audit records that could not be written",
            self.audit_failures.clone(),
        );
        let gauges = &self.gauges;
        for (name, help, gauge) in [
            ("open_grants", "Open grants", &gauges.grants),
            ("open_streams", "Open application streams", &gauges.streams),
            (
                "open_connections",
                "Open client connections",
                &gauges.connections,
            ),
            ("clients", "Enrolled clients", &gauges.clients),
            ("locked", "1 while the node is locked", &gauges.locked),
            (
                "config_valid",
                "1 while the configuration is valid",
                &gauges.config_valid,
            ),
            (
                "audit_writable",
                "1 while the audit log accepts records",
                &gauges.audit_writable,
            ),
            (
                "relay_connected",
                "1 while the tunnel to the relay is online",
                &gauges.relay_connected,
            ),
        ] {
            registry.register(format!("hub_guard_{name}"), help, gauge.clone());
        }
        drop(registry);
    }

    pub fn decision(&self, action: AuditAction, outcome: Result<(), DenyCode>) {
        let result = outcome.map_or_else(
            |code| short(code.proto_name(), "DENY_CODE_"),
            |()| "allowed".to_owned(),
        );
        self.decisions
            .get_or_create(&vec![
                ("action", short(action.proto_name(), "AUDIT_ACTION_")),
                ("result", result),
            ])
            .inc();
    }

    pub fn refused(&self, reason: Refused) {
        self.refused
            .get_or_create(&vec![("reason", reason.label().to_owned())])
            .inc();
    }

    pub fn signal(&self, delivered: bool) {
        let result = if delivered { "delivered" } else { "failed" };
        self.signals
            .get_or_create(&vec![("result", result.to_owned())])
            .inc();
    }

    pub fn audit_failure(&self) {
        self.audit_failures.inc();
    }

    pub fn relay_connected(&self, connected: bool) {
        self.gauges.relay_connected.set(i64::from(connected));
    }

    pub fn levels(&self, levels: Levels) {
        let gauges = &self.gauges;
        for (gauge, value) in [
            (&gauges.grants, levels.grants),
            (&gauges.streams, levels.streams),
            (&gauges.connections, levels.connections),
            (&gauges.clients, levels.clients),
            (&gauges.locked, usize::from(levels.locked)),
            (&gauges.config_valid, usize::from(levels.config_valid)),
            (&gauges.audit_writable, usize::from(levels.audit_writable)),
        ] {
            gauge.set(i64::try_from(value).unwrap_or(i64::MAX));
        }
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        encode(&mut text, &lock(&self.registry)).expect("writing to a string");
        text
    }
}

fn short(name: &str, prefix: &str) -> String {
    name.trim_start_matches(prefix).to_ascii_lowercase()
}
