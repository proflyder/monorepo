use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hub_policy::{GrantKey, Usage};
use hub_protocol::key::ClientId;
use tokio_util::sync::CancellationToken;

use crate::lock;

const MAX_CHANNELS_PER_CLIENT: usize = 32;
const MAX_STREAMS_PER_CLIENT: usize = 64;
const MAX_STREAMS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("too many open connections")]
pub struct TooManyConnections;

#[derive(Debug, Default)]
pub struct Counters {
    streams: AtomicU64,
    to_app: AtomicU64,
    from_app: AtomicU64,
}

impl Counters {
    pub fn opened(&self) {
        self.streams.fetch_add(1, Ordering::Relaxed);
    }

    pub fn to_app(&self, bytes: usize) {
        self.to_app
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    pub fn from_app(&self, bytes: usize) {
        self.from_app
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    fn usage(&self) -> Usage {
        Usage {
            streams: self.streams.load(Ordering::Relaxed),
            to_app_bytes: self.to_app.load(Ordering::Relaxed),
            from_app_bytes: self.from_app.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug)]
struct Entry {
    client: ClientId,
    grant: Option<GrantKey>,
    token: CancellationToken,
}

#[derive(Debug, Default)]
struct State {
    last: u64,
    entries: HashMap<u64, Entry>,
    counters: HashMap<GrantKey, Arc<Counters>>,
}

#[derive(Debug, Default)]
pub struct Connections(Mutex<State>);

#[derive(Clone, Debug)]
pub struct Registration {
    pub id: u64,
    pub token: CancellationToken,
}

impl Connections {
    pub fn register(&self, client: &ClientId) -> Result<Registration, TooManyConnections> {
        let mut state = lock(&self.0);
        let own = state
            .entries
            .values()
            .filter(|entry| entry.grant.is_none() && entry.client == *client)
            .count();
        if own >= MAX_CHANNELS_PER_CLIENT {
            return Err(TooManyConnections);
        }
        state.last += 1;
        let registration = Registration {
            id: state.last,
            token: CancellationToken::new(),
        };
        state.entries.insert(
            registration.id,
            Entry {
                client: client.clone(),
                grant: None,
                token: registration.token.clone(),
            },
        );
        drop(state);
        Ok(registration)
    }

    pub fn attach(&self, id: u64, grant: &GrantKey) -> Result<Arc<Counters>, TooManyConnections> {
        let mut state = lock(&self.0);
        let streams = || {
            state
                .entries
                .values()
                .filter_map(|entry| entry.grant.as_ref())
        };
        let own = streams().filter(|key| key.client == grant.client).count();
        if own >= MAX_STREAMS_PER_CLIENT || streams().count() >= MAX_STREAMS {
            return Err(TooManyConnections);
        }
        let entry = state.entries.get_mut(&id).ok_or(TooManyConnections)?;
        entry.grant = Some(grant.clone());
        let counters = state.counters.entry(grant.clone()).or_default().clone();
        drop(state);
        Ok(counters)
    }

    pub fn detach(&self, id: u64) {
        if let Some(entry) = lock(&self.0).entries.get_mut(&id) {
            entry.grant = None;
        }
    }

    pub fn remove(&self, id: u64) {
        lock(&self.0).entries.remove(&id);
    }

    pub fn end_grant(&self, grant: &GrantKey) -> Usage {
        let mut state = lock(&self.0);
        state
            .entries
            .values()
            .filter(|entry| entry.grant.as_ref() == Some(grant))
            .for_each(|entry| entry.token.cancel());
        state
            .counters
            .remove(grant)
            .map(|counters| counters.usage())
            .unwrap_or_default()
    }

    pub fn end_client(&self, client: &ClientId) {
        lock(&self.0)
            .entries
            .values()
            .filter(|entry| entry.client == *client)
            .for_each(|entry| entry.token.cancel());
    }

    #[must_use]
    pub fn streams_of(&self, grant: &GrantKey) -> usize {
        self.count(|entry| entry.grant.as_ref() == Some(grant))
    }

    #[must_use]
    pub fn streams(&self) -> usize {
        self.count(|entry| entry.grant.is_some())
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.count(|_| true)
    }

    fn count(&self, matches: impl Fn(&Entry) -> bool) -> usize {
        lock(&self.0)
            .entries
            .values()
            .filter(|entry| matches(entry))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::key::AppId;

    use super::*;

    fn client(letter: &str) -> ClientId {
        ClientId::parse(&letter.repeat(32)).expect("client")
    }

    fn grant(letter: &str) -> GrantKey {
        GrantKey {
            client: client(letter),
            app: AppId::parse("terminal").expect("app"),
        }
    }

    #[test]
    fn ending_a_grant_closes_its_streams_and_reports_their_use() {
        let connections = Connections::default();
        let channel = connections.register(&client("a")).expect("channel");
        let stream = connections.register(&client("a")).expect("stream");
        let counters = connections
            .attach(stream.id, &grant("a"))
            .expect("attached");
        counters.opened();
        counters.to_app(3);
        counters.from_app(5);
        assert_eq!(connections.streams_of(&grant("a")), 1);
        let usage = connections.end_grant(&grant("a"));
        assert_eq!(
            (usage.streams, usage.to_app_bytes, usage.from_app_bytes),
            (1, 3, 5)
        );
        assert!(stream.token.is_cancelled());
        assert!(!channel.token.is_cancelled());
        connections.end_client(&client("a"));
        assert!(channel.token.is_cancelled());
    }

    #[test]
    fn channels_and_streams_are_limited() {
        let connections = Connections::default();
        let mut channels = Vec::new();
        for _ in 0..MAX_CHANNELS_PER_CLIENT {
            channels.push(connections.register(&client("a")).expect("channel"));
        }
        assert!(connections.register(&client("a")).is_err());
        assert!(connections.register(&client("b")).is_ok());
        connections.remove(channels[0].id);
        assert!(connections.register(&client("a")).is_ok());

        let connections = Connections::default();
        for letter in ["a", "b", "c", "d"] {
            for _ in 0..MAX_STREAMS_PER_CLIENT {
                let stream = connections.register(&client(letter)).expect("channel");
                connections
                    .attach(stream.id, &grant(letter))
                    .expect("stream");
            }
            let extra = connections.register(&client(letter)).expect("channel");
            assert!(connections.attach(extra.id, &grant(letter)).is_err());
        }
        let extra = connections.register(&client("e")).expect("channel");
        assert!(connections.attach(extra.id, &grant("e")).is_err());
    }
}
