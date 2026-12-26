use hub_policy::{Grant, GrantStore as _, Policy as _, Term};
use hub_protocol::channel::{
    AppStatus, ClientList, DenyCode, EnrolledClient, Grant as GrantMessage, GrantList,
    HistoryEntry, HistoryPage, ListHistory, NodeStatus, Role,
};
use hub_protocol::contract::{MAX_HISTORY_PAGE, MAX_LIST_ENTRIES};
use hub_protocol::key::AppId;

use super::{Access, Refusal, clock};
use crate::audit::StoredEvent;
use crate::state::Client;
use crate::{unix_ms, whole_seconds};

impl Access {
    pub fn status(&self, client: &Client) -> NodeStatus {
        let config = self.config.current();
        let app_status = |role: Role, app: &AppId| {
            let (max_duration_s, until_revoked) = match config.rules.longest_term(role, app)? {
                Term::Timed(longest) => (whole_seconds(longest), false),
                Term::UntilRevoked => (0, true),
            };
            Some(AppStatus {
                app_id: app.to_string(),
                state: self.app_health.state(app).into(),
                max_duration_s,
                until_revoked,
                ..AppStatus::default()
            })
        };
        let assistant_apps = if client.role == Role::ROLE_OWNER {
            let status = |app| app_status(Role::ROLE_ASSISTANT, app);
            config.apps.keys().filter_map(status).collect()
        } else {
            Vec::new()
        };
        NodeStatus {
            node_id: self.node_id.to_string(),
            node_name: config.node_name.clone(),
            locked: self.node_lock.is_locked(),
            role: client.role.into(),
            policy_revision: config.rules.revision(),
            apps: client
                .apps
                .iter()
                .filter_map(|app| app_status(client.role, app))
                .collect(),
            assistant_apps,
            at_unix_ms: unix_ms(self.clock.wall_time()),
            clock_fault: clock::fault(&*self.clock, self.recorder.latest_unix_ms()).into(),
            guard_version: env!("CARGO_PKG_VERSION").to_owned(),
            ..NodeStatus::default()
        }
    }

    pub fn list_grants(&self, client: &Client) -> GrantList {
        let id = client.id();
        let all = client.role == Role::ROLE_OWNER;
        GrantList {
            grants: self
                .grant_messages()
                .into_iter()
                .filter(|grant| all || grant.client_id == id.as_str())
                .take(MAX_LIST_ENTRIES)
                .collect(),
            ..GrantList::default()
        }
    }

    #[must_use]
    pub fn open_grants(&self) -> Vec<Grant> {
        self.grants.list(self.clock.boot_time())
    }

    #[must_use]
    pub fn grant_messages(&self) -> Vec<GrantMessage> {
        self.open_grants()
            .iter()
            .map(|grant| self.grant_message(grant))
            .collect()
    }

    #[must_use]
    pub fn enrolled_clients(&self) -> Vec<Client> {
        self.clients.list()
    }

    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.node_lock.is_locked()
    }

    pub(super) fn grant_message(&self, grant: &Grant) -> GrantMessage {
        let remaining = grant.remaining(self.clock.boot_time()).unwrap_or_default();
        GrantMessage {
            client_id: grant.key.client.to_string(),
            app_id: grant.key.app.to_string(),
            role: grant.role.into(),
            remaining_s: whole_seconds(remaining),
            until_revoked: grant.lasts_until_revoked(),
            opened_at_unix_ms: unix_ms(grant.opened_at),
            open_streams: u32::try_from(self.connections.streams_of(&grant.key))
                .unwrap_or(u32::MAX),
            ..GrantMessage::default()
        }
    }

    pub fn list_clients(&self, client: &Client) -> Result<ClientList, Refusal> {
        only_owner(client)?;
        let entry = |client: Client| EnrolledClient {
            client_id: client.id().to_string(),
            role: client.role.into(),
            last_seen_unix_ms: unix_ms(client.last_seen),
            name: client.name,
            ..EnrolledClient::default()
        };
        Ok(ClientList {
            clients: self.clients.list().into_iter().map(entry).collect(),
            ..ClientList::default()
        })
    }

    pub fn history(&self, client: &Client, request: &ListHistory) -> Result<HistoryPage, Refusal> {
        only_owner(client)?;
        let size = match request.page_size {
            0 => MAX_HISTORY_PAGE,
            size => size.min(MAX_HISTORY_PAGE),
        };
        let before = (request.before_sequence > 0).then_some(request.before_sequence);
        let page = self
            .recorder
            .trail()
            .page(before, usize::try_from(size).unwrap_or_default())
            .map_err(|_| DenyCode::DENY_CODE_AUDIT_UNAVAILABLE)?;
        let next = page.last().map_or(0, |(sequence, _)| *sequence);
        Ok(HistoryPage {
            next_before_sequence: if next > 1 { next } else { 0 },
            entries: page.into_iter().map(history_entry).collect(),
            ..HistoryPage::default()
        })
    }
}

fn only_owner(client: &Client) -> Result<(), DenyCode> {
    if client.role == Role::ROLE_OWNER {
        Ok(())
    } else {
        Err(DenyCode::DENY_CODE_ROLE_FORBIDDEN)
    }
}

fn history_entry((sequence, event): (u64, StoredEvent)) -> HistoryEntry {
    HistoryEntry {
        sequence,
        at_unix_ms: event.at_unix_ms,
        action: event.action().into(),
        allowed: event.allowed,
        deny_code: event.deny_code().into(),
        client_id: event.client.unwrap_or_default(),
        client_name: event.client_name.unwrap_or_default(),
        app_id: event.app.unwrap_or_default(),
        target_client_id: event.target.unwrap_or_default(),
        duration_s: event
            .duration_s
            .and_then(|seconds| u32::try_from(seconds).ok())
            .unwrap_or_default(),
        ..HistoryEntry::default()
    }
}
