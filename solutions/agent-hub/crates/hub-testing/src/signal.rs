use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use hub_protocol::common::{Signal, SignalKind};
use hub_protocol::contract::{SIGNAL_ID_BYTES, SIGNAL_REF_BYTES};
use hub_protocol::key::NodeId;
use hub_protocol::port::{SignalSink, SignalUndelivered};

use crate::lock;

#[derive(Debug, Default)]
pub struct MemorySignals {
    delivered: Mutex<Vec<Signal>>,
    refusing: AtomicBool,
}

impl MemorySignals {
    #[must_use]
    pub fn delivered(&self) -> Vec<Signal> {
        lock(&self.delivered).clone()
    }

    pub fn refuse(&self, refusing: bool) {
        self.refusing.store(refusing, Ordering::SeqCst);
    }
}

impl SignalSink for MemorySignals {
    async fn deliver(&self, signal: Signal) -> Result<(), SignalUndelivered> {
        if self.refusing.load(Ordering::SeqCst) {
            return Err(SignalUndelivered);
        }
        lock(&self.delivered).push(signal);
        Ok(())
    }
}

#[must_use]
pub fn signal(node: &NodeId) -> Signal {
    Signal {
        signal_id: vec![1; SIGNAL_ID_BYTES],
        kind: SignalKind::SIGNAL_KIND_NEEDS_APPROVAL.into(),
        node_id: node.to_string(),
        r#ref: vec![2; SIGNAL_REF_BYTES],
        occurred_at_unix_ms: 1_767_225_600_000,
        ..Signal::default()
    }
}
