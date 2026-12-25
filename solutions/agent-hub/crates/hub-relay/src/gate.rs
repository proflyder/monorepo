use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::lock;

const WINDOW: Duration = Duration::from_secs(60);
const BLOCK: Duration = Duration::from_secs(60);
const MAX_ADDRESSES: usize = 4096;
const IPV6_NETWORK: u128 = u128::MAX << 64;

#[derive(Clone, Copy, Debug)]
pub struct GateLimits {
    pub pending: usize,
    pub pending_per_address: usize,
    pub failures_per_minute: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("too many connections wait for their first bytes")]
    Full,
    #[error("too many connections of this address wait for their first bytes")]
    AddressFull,
    #[error("the address failed too often")]
    Blocked,
}

#[derive(Debug)]
struct Address {
    pending: usize,
    failures: u32,
    window_start: Instant,
    blocked_until: Option<Instant>,
}

impl Address {
    const fn new(now: Instant) -> Self {
        Self {
            pending: 0,
            failures: 0,
            window_start: now,
            blocked_until: None,
        }
    }

    fn is_blocked(&self, now: Instant) -> bool {
        self.blocked_until.is_some_and(|until| now < until)
    }

    fn is_idle(&self, now: Instant) -> bool {
        self.pending == 0 && !self.is_blocked(now) && now - self.window_start >= WINDOW
    }

    fn fail(&mut self, limit: u32, now: Instant) {
        if now - self.window_start >= WINDOW {
            self.window_start = now;
            self.failures = 0;
        }
        self.failures += 1;
        if self.failures >= limit {
            self.failures = 0;
            self.blocked_until = Some(now + BLOCK);
        }
    }
}

#[derive(Debug, Default)]
struct State {
    pending: usize,
    addresses: HashMap<IpAddr, Address>,
}

#[derive(Clone, Debug)]
pub struct Gate {
    limits: GateLimits,
    state: Arc<Mutex<State>>,
}

impl Gate {
    #[must_use]
    pub fn new(limits: GateLimits) -> Self {
        Self {
            limits,
            state: Arc::default(),
        }
    }

    pub fn enter(&self, address: IpAddr) -> Result<Pass, Refused> {
        let now = Instant::now();
        let address = network(address);
        let mut state = lock(&self.state);
        if state.pending >= self.limits.pending {
            return Err(Refused::Full);
        }
        if state.addresses.len() >= MAX_ADDRESSES && !state.addresses.contains_key(&address) {
            state.addresses.retain(|_, entry| !entry.is_idle(now));
            if state.addresses.len() >= MAX_ADDRESSES {
                return Err(Refused::Full);
            }
        }
        let entry = state
            .addresses
            .entry(address)
            .or_insert_with(|| Address::new(now));
        if entry.is_blocked(now) {
            return Err(Refused::Blocked);
        }
        if entry.pending >= self.limits.pending_per_address {
            return Err(Refused::AddressFull);
        }
        entry.pending += 1;
        state.pending += 1;
        drop(state);
        Ok(Pass {
            gate: self.clone(),
            address,
        })
    }

    #[must_use]
    pub fn pending(&self) -> usize {
        lock(&self.state).pending
    }
}

#[derive(Debug)]
pub struct Pass {
    gate: Gate,
    address: IpAddr,
}

impl Pass {
    pub fn fail(self) {
        let Some(limit) = self.gate.limits.failures_per_minute else {
            return;
        };
        let mut state = lock(&self.gate.state);
        if let Some(entry) = state.addresses.get_mut(&self.address) {
            entry.fail(limit, Instant::now());
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut state = lock(&self.gate.state);
        state.pending -= 1;
        if let Some(entry) = state.addresses.get_mut(&self.address) {
            entry.pending -= 1;
        }
    }
}

fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => Ipv6Addr::from_bits(address.to_bits() & IPV6_NETWORK).into(),
        address => address,
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::advance;

    use super::*;

    fn gate() -> Gate {
        Gate::new(GateLimits {
            pending: 3,
            pending_per_address: 2,
            failures_per_minute: Some(5),
        })
    }

    fn address(text: &str) -> IpAddr {
        text.parse().expect("address")
    }

    #[tokio::test]
    async fn one_address_cannot_take_every_place() {
        let gate = gate();
        let first = gate.enter(address("192.0.2.1")).expect("first");
        let _second = gate.enter(address("::ffff:192.0.2.1")).expect("second");
        let refused = gate.enter(address("192.0.2.1")).err();
        assert_eq!(refused, Some(Refused::AddressFull));
        let _other = gate.enter(address("192.0.2.2")).expect("other");
        assert_eq!(gate.enter(address("192.0.2.3")).err(), Some(Refused::Full));
        drop(first);
        assert!(gate.enter(address("192.0.2.1")).is_ok());
    }

    #[tokio::test]
    async fn an_ipv6_network_counts_as_one_address() {
        let gate = gate();
        let _first = gate.enter(address("2001:db8::1")).expect("first");
        let _second = gate.enter(address("2001:db8::2")).expect("second");
        let refused = gate.enter(address("2001:db8::3")).err();
        assert_eq!(refused, Some(Refused::AddressFull));
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_failures_block_an_address_for_a_minute() {
        let gate = gate();
        for _ in 0..5 {
            gate.enter(address("192.0.2.1")).expect("enter").fail();
        }
        assert_eq!(
            gate.enter(address("192.0.2.1")).err(),
            Some(Refused::Blocked)
        );
        assert!(gate.enter(address("192.0.2.2")).is_ok());
        advance(BLOCK).await;
        assert!(gate.enter(address("192.0.2.1")).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn slow_failures_do_not_add_up() {
        let gate = gate();
        for _ in 0..12 {
            gate.enter(address("192.0.2.1")).expect("enter").fail();
            advance(WINDOW / 4).await;
        }
        assert_eq!(gate.pending(), 0);
    }
}
