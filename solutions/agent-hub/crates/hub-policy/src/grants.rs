use std::collections::HashMap;
use std::sync::Mutex;

use hub_protocol::key::ClientId;
use hub_protocol::port::BootTime;

use crate::{Grant, GrantKey, GrantStore, lock};

#[derive(Debug, Default)]
pub struct GrantTable(Mutex<HashMap<GrantKey, Grant>>);

impl GrantTable {
    #[must_use]
    pub fn is_active(&self, key: &GrantKey, now: BootTime) -> bool {
        lock(&self.0)
            .get(key)
            .is_some_and(|grant| grant.remaining(now).is_some())
    }

    #[must_use]
    pub fn take(&self, key: &GrantKey) -> Option<Grant> {
        lock(&self.0).remove(key)
    }

    #[must_use]
    pub fn take_where(&self, mut matches: impl FnMut(&Grant) -> bool) -> Vec<Grant> {
        lock(&self.0)
            .extract_if(|_, grant| matches(grant))
            .map(|(_, grant)| grant)
            .collect()
    }

    #[must_use]
    pub fn take_expired(&self, now: BootTime) -> Vec<Grant> {
        self.take_where(|grant| grant.remaining(now).is_none())
    }
}

impl GrantStore for GrantTable {
    fn put(&self, grant: Grant) {
        lock(&self.0).insert(grant.key.clone(), grant);
    }

    fn active(&self, key: &GrantKey, now: BootTime) -> Option<Grant> {
        lock(&self.0)
            .get(key)
            .filter(|grant| grant.remaining(now).is_some())
            .cloned()
    }

    fn list(&self, now: BootTime) -> Vec<Grant> {
        let mut grants: Vec<Grant> = lock(&self.0)
            .values()
            .filter(|grant| grant.remaining(now).is_some())
            .cloned()
            .collect();
        grants.sort_by(|left, right| {
            (&left.key.client, &left.key.app).cmp(&(&right.key.client, &right.key.app))
        });
        grants
    }

    fn close(&self, key: &GrantKey) -> bool {
        self.take(key).is_some()
    }

    fn close_client(&self, client: &ClientId) -> usize {
        self.take_where(|grant| grant.depends_on(client)).len()
    }

    fn close_all(&self) -> usize {
        self.take_where(|_| true).len()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use hub_protocol::channel::Role;
    use hub_protocol::key::AppId;

    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn at(seconds: u64) -> BootTime {
        BootTime::since_boot(Duration::from_secs(seconds))
    }

    fn key(client: &str, app: &str) -> GrantKey {
        GrantKey {
            client: ClientId::parse(&client.repeat(32)).expect("client"),
            app: AppId::parse(app).expect("app"),
        }
    }

    fn table() -> GrantTable {
        let table = GrantTable::default();
        for (client, app, seconds) in [("a", "one", 10), ("a", "two", 20), ("b", "one", 30)] {
            table.put(Grant {
                approved_by: key(client, app).client,
                key: key(client, app),
                role: Role::ROLE_OWNER,
                opened_at: SystemTime::UNIX_EPOCH,
                deadline: at(seconds),
            });
        }
        table
    }

    #[test]
    fn an_expired_grant_is_inactive_before_it_is_swept() {
        let table = table();
        assert!(table.is_active(&key("a", "one"), at(9)));
        assert!(!table.is_active(&key("a", "one"), at(10)));
        assert!(table.active(&key("a", "one"), at(10)).is_none());
        assert_eq!(table.list(at(10)).len(), 2);
        assert_eq!(table.take_expired(at(10)).len(), 1);
        assert!(table.take_expired(at(10)).is_empty());
    }

    #[test]
    fn a_suspend_of_two_hours_ends_every_shorter_grant() {
        let table = table();
        let after = at(1).saturating_add(HOUR * 2);
        assert!(table.list(after).is_empty());
        assert_eq!(table.take_expired(after).len(), 3);
    }

    #[test]
    fn closing_reports_what_was_open() {
        let table = table();
        assert!(table.close(&key("b", "one")));
        assert!(!table.close(&key("b", "one")));
        assert_eq!(table.close_client(&key("a", "one").client), 2);
        assert_eq!(table.close_all(), 0);
    }

    #[test]
    fn grants_are_listed_in_a_stable_order() {
        let listed: Vec<GrantKey> = table().list(at(0)).into_iter().map(|g| g.key).collect();
        assert_eq!(listed, [key("a", "one"), key("a", "two"), key("b", "one")]);
    }
}
