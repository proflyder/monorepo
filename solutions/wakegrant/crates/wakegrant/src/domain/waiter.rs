use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use super::Purpose;

type Key = (String, Purpose);

#[derive(Debug, Default)]
pub struct Waiters {
    current: Mutex<HashMap<Key, Arc<Notify>>>,
}

pub struct Waiter {
    waiters: Arc<Waiters>,
    key: Key,
    notify: Arc<Notify>,
}

impl Waiters {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn replace(self: &Arc<Self>, machine: &str, purpose: Purpose) -> Waiter {
        let key = (machine.to_owned(), purpose);
        let notify = Arc::new(Notify::new());
        let previous = self
            .current
            .lock()
            .expect("waiter lock")
            .insert(key.clone(), Arc::clone(&notify));
        if let Some(previous) = previous {
            previous.notify_one();
        }
        Waiter {
            waiters: Arc::clone(self),
            key,
            notify,
        }
    }

    pub fn wake(&self, machine: &str, purpose: Purpose) {
        let current = self.current.lock().expect("waiter lock");
        if let Some(notify) = current.get(&(machine.to_owned(), purpose)) {
            notify.notify_one();
        }
    }
}

impl Waiter {
    pub async fn notified(&self) {
        self.notify.notified().await;
    }

    #[must_use]
    pub fn is_current(&self) -> bool {
        self.waiters
            .current
            .lock()
            .expect("waiter lock")
            .get(&self.key)
            .is_some_and(|notify| Arc::ptr_eq(notify, &self.notify))
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let mut current = self.waiters.current.lock().expect("waiter lock");
        if current
            .get(&self.key)
            .is_some_and(|notify| Arc::ptr_eq(notify, &self.notify))
        {
            current.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    async fn woken(waiter: &Waiter) -> bool {
        tokio::time::timeout(Duration::from_millis(50), waiter.notified())
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn a_waiter_is_woken_only_for_its_own_purpose() {
        let waiters = Arc::new(Waiters::new());
        let unlock = waiters.replace("komp", Purpose::Unlock);
        waiters.wake("komp", Purpose::Logon);
        assert!(!woken(&unlock).await);
        waiters.wake("komp", Purpose::Unlock);
        assert!(woken(&unlock).await);
        assert!(unlock.is_current());
    }

    #[tokio::test]
    async fn a_newer_waiter_replaces_the_older_one() {
        let waiters = Arc::new(Waiters::new());
        let older = waiters.replace("komp", Purpose::Unlock);
        let logon = waiters.replace("komp", Purpose::Logon);
        let newer = waiters.replace("komp", Purpose::Unlock);
        assert!(woken(&older).await);
        assert!(!older.is_current());
        assert!(logon.is_current());
        drop(older);
        assert!(newer.is_current());
        waiters.wake("komp", Purpose::Unlock);
        assert!(woken(&newer).await);
        drop(newer);
        assert_eq!(waiters.current.lock().expect("lock").len(), 1);
    }
}
