use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

#[derive(Debug, Default)]
pub struct Access {
    clients: Mutex<Option<BTreeSet<String>>>,
    changed: Notify,
}

impl Access {
    pub fn set(&self, clients: BTreeSet<String>) {
        *self.clients() = Some(clients);
        self.changed.notify_one();
    }

    pub fn is_open(&self, client: &str) -> bool {
        self.clients()
            .as_ref()
            .is_some_and(|clients| clients.contains(client))
    }

    pub fn is_ended(&self, client: &str) -> bool {
        self.clients()
            .as_ref()
            .is_some_and(|clients| !clients.contains(client))
    }

    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    fn clients(&self) -> MutexGuard<'_, Option<BTreeSet<String>>> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn before_the_first_list_access_is_neither_open_nor_ended() {
        let access = Access::default();
        assert!(!access.is_open("a") && !access.is_ended("a"));
        access.set(BTreeSet::from(["a".to_owned()]));
        assert!(access.is_open("a") && !access.is_ended("a"));
        assert!(!access.is_open("b") && access.is_ended("b"));
    }
}
