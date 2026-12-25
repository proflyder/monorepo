use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::agent_signal::AgentSignal;

pub const REMEMBERED: Duration = Duration::from_secs(2 * 60 * 60);
pub const WINDOW: Duration = Duration::from_secs(60);
pub const PER_WINDOW: u32 = 60;
pub const PER_NODE_AND_WINDOW: u32 = 30;

#[derive(Debug)]
pub enum Admission {
    Deliver(Claim),
    Duplicate,
    InProgress,
    Limited { retry_after: Duration },
}

#[derive(Debug, Clone, Copy)]
enum Stage {
    Sending,
    Delivered(Instant),
}

#[derive(Debug)]
struct Budget {
    since: Instant,
    spent: u32,
    by_node: HashMap<String, u32>,
}

impl Budget {
    fn new(since: Instant) -> Self {
        Self {
            since,
            spent: 0,
            by_node: HashMap::new(),
        }
    }

    fn spend(&mut self, node: &str, now: Instant) -> Result<(), Duration> {
        if now - self.since >= WINDOW {
            *self = Self::new(now);
        }
        let used = self.by_node.get(node).copied().unwrap_or_default();
        if self.spent >= PER_WINDOW || used >= PER_NODE_AND_WINDOW {
            return Err(WINDOW.saturating_sub(now - self.since));
        }
        self.spent += 1;
        self.by_node.insert(node.to_owned(), used + 1);
        Ok(())
    }
}

#[derive(Debug)]
struct State {
    signals: HashMap<String, Stage>,
    budget: Budget,
}

#[derive(Debug)]
pub struct Gate(Mutex<State>);

impl Default for Gate {
    fn default() -> Self {
        Self(Mutex::new(State {
            signals: HashMap::new(),
            budget: Budget::new(Instant::now()),
        }))
    }
}

impl Gate {
    #[must_use]
    pub fn admit(self: &Arc<Self>, signal: &AgentSignal) -> Admission {
        let now = Instant::now();
        let mut state = self.lock();
        state.signals.retain(|_, stage| match stage {
            Stage::Sending => true,
            Stage::Delivered(at) => now - *at < REMEMBERED,
        });
        match state.signals.get(&signal.signal_id) {
            Some(Stage::Delivered(_)) => return Admission::Duplicate,
            Some(Stage::Sending) => return Admission::InProgress,
            None => {}
        }
        if let Err(retry_after) = state.budget.spend(&signal.node_id, now) {
            return Admission::Limited { retry_after };
        }
        state
            .signals
            .insert(signal.signal_id.clone(), Stage::Sending);
        drop(state);
        Admission::Deliver(Claim {
            gate: Arc::clone(self),
            signal_id: signal.signal_id.clone(),
            delivered: false,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub struct Claim {
    gate: Arc<Gate>,
    signal_id: String,
    delivered: bool,
}

impl Claim {
    pub fn delivered(mut self) {
        self.delivered = true;
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let signal_id = std::mem::take(&mut self.signal_id);
        let mut state = self.gate.lock();
        if self.delivered {
            state
                .signals
                .insert(signal_id, Stage::Delivered(Instant::now()));
        } else {
            state.signals.remove(&signal_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_signal::Kind;

    fn signal(id: u32, node: &str) -> AgentSignal {
        AgentSignal {
            signal_id: format!("{id:032x}"),
            kind: Kind::Finished,
            node_id: node.to_owned(),
            reference: "0".repeat(32),
            occurred_at_unix_ms: 1,
        }
    }

    fn claim(gate: &Arc<Gate>, signal: &AgentSignal) -> Claim {
        match gate.admit(signal) {
            Admission::Deliver(claim) => claim,
            other => panic!("not admitted: {other:?}"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_delivered_signal_is_remembered_for_a_limited_time() {
        let gate = Arc::new(Gate::default());
        let signal = signal(1, "a");
        let first = claim(&gate, &signal);
        assert!(matches!(gate.admit(&signal), Admission::InProgress));
        first.delivered();
        assert!(matches!(gate.admit(&signal), Admission::Duplicate));
        tokio::time::advance(REMEMBERED).await;
        assert!(matches!(gate.admit(&signal), Admission::Deliver(_)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_delivery_can_be_repeated() {
        let gate = Arc::new(Gate::default());
        let signal = signal(1, "a");
        drop(claim(&gate, &signal));
        claim(&gate, &signal).delivered();
        assert!(matches!(gate.admit(&signal), Admission::Duplicate));
    }

    #[tokio::test(start_paused = true)]
    async fn one_node_cannot_use_the_budget_of_the_others() {
        let gate = Arc::new(Gate::default());
        for id in 0..PER_NODE_AND_WINDOW {
            claim(&gate, &signal(id, "a")).delivered();
        }
        let refused = gate.admit(&signal(100, "a"));
        assert!(matches!(refused, Admission::Limited { retry_after } if retry_after == WINDOW));
        assert!(matches!(gate.admit(&signal(0, "a")), Admission::Duplicate));
        for id in 200..200 + PER_WINDOW - PER_NODE_AND_WINDOW {
            claim(&gate, &signal(id, "b")).delivered();
        }
        let refused = gate.admit(&signal(300, "c"));
        assert!(matches!(refused, Admission::Limited { .. }));
        tokio::time::advance(WINDOW).await;
        claim(&gate, &signal(100, "a")).delivered();
    }
}
