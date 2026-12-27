mod approvals;
mod clock;
mod desk;
mod enrolment;
mod grants;
mod health;
mod streams;
mod views;

pub use approvals::Caller;
pub use desk::{Candidate, DeskError, INVITE_TTL, Invitation, NewClient, Outcome, Purpose, Ticket};
pub use enrolment::{
    EnrolmentRequest, Finished, OpenError, OpenInvite, PendingEnrolment, PreparedKeys,
};
pub use grants::{StreamLease, TaskGrants, TaskWeight};
pub use streams::{Counters, Registration, TooManyConnections};

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_identity::attestation::AttestationVerifier;
use hub_identity::entropy::Entropy;
use hub_policy::challenge::ChallengeBook;
use hub_policy::grants::GrantTable;
use hub_policy::limits::{Lockout, RateLimit};
use hub_policy::{AuditEvent, Grant, GrantKey, GrantStore as _};
use hub_protocol::channel::{AuditAction, DenyCode};
use hub_protocol::key::{ClientId, NodeId, PublicKey};
use hub_protocol::port::Clock;
use tokio::sync::watch;

use crate::audit::Recorder;
use crate::config::LiveConfig;
use crate::metrics::{Levels, Metrics};
use crate::state::{Client, ClientRegistry, Judge, NodeLock, RegistryError, StandingGrants};
use crate::whole_seconds;

use desk::Desk;
use health::AppHealth;
use streams::Connections;

const REQUEST_BURST: u32 = 200;
const REQUESTS_PER_SECOND: u32 = 20;
const NONCE_BURST: u32 = 16;
const NONCES_PER_SECOND: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("refused: {code:?}")]
pub struct Refusal {
    pub code: DenyCode,
    pub retry_after_s: u32,
}

impl Refusal {
    fn later(code: DenyCode, wait: Duration) -> Self {
        Self {
            code,
            retry_after_s: whole_seconds(wait).max(1),
        }
    }
}

impl From<DenyCode> for Refusal {
    fn from(code: DenyCode) -> Self {
        Self {
            code,
            retry_after_s: 0,
        }
    }
}

pub struct Parts {
    pub node: PublicKey,
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
    pub attestation: Arc<dyn AttestationVerifier>,
    pub config: Arc<LiveConfig>,
    pub recorder: Recorder,
    pub metrics: Arc<Metrics>,
}

pub struct Access {
    node: PublicKey,
    node_id: NodeId,
    clock: Arc<dyn Clock>,
    entropy: Arc<dyn Entropy>,
    attestation: Arc<dyn AttestationVerifier>,
    config: Arc<LiveConfig>,
    recorder: Recorder,
    metrics: Arc<Metrics>,
    clients: ClientRegistry,
    node_lock: NodeLock,
    grants: GrantTable,
    standing: StandingGrants,
    challenges: ChallengeBook,
    lockout: Lockout<ClientId>,
    requests: RateLimit<ClientId>,
    connections: Connections,
    app_health: AppHealth,
    desk: Arc<Desk>,
    task_grants: watch::Sender<TaskGrants>,
    enrolment_nonces: RateLimit<Option<ClientId>>,
    transition: Mutex<()>,
}

impl Access {
    pub fn load(parts: Parts, state: &Path) -> Result<Self, RegistryError> {
        let node_id = NodeId::from(parts.node.digest());
        let clients = ClientRegistry::load(state.join("clients.json"))?;
        let judge = Judge {
            node: &node_id,
            clients: &clients,
            config: &parts.config,
        };
        let (standing, kept) = StandingGrants::load(state.join("grants.json"), judge);
        let access = Self {
            node_id,
            node: parts.node,
            clock: parts.clock,
            entropy: parts.entropy,
            attestation: parts.attestation,
            config: parts.config,
            recorder: parts.recorder,
            metrics: parts.metrics,
            clients,
            node_lock: NodeLock::load(state.join("locked")),
            grants: GrantTable::default(),
            standing,
            challenges: ChallengeBook::default(),
            lockout: Lockout::default(),
            requests: RateLimit::new(REQUEST_BURST, REQUESTS_PER_SECOND),
            connections: Connections::default(),
            app_health: AppHealth::default(),
            desk: Arc::default(),
            task_grants: watch::Sender::default(),
            enrolment_nonces: RateLimit::new(NONCE_BURST, NONCES_PER_SECOND),
            transition: Mutex::default(),
        };
        access.reopen(kept);
        Ok(access)
    }

    fn reopen(&self, kept: Vec<Grant>) {
        let open = !self.node_lock.is_locked();
        for grant in kept.iter().filter(|_| open) {
            self.grants.put(grant.clone());
        }
        let dropped: Vec<GrantKey> = kept
            .into_iter()
            .filter(|_| !open)
            .map(|grant| grant.key)
            .collect();
        if let Err(error) = self.standing.forget(&dropped) {
            tracing::error!(%error, "the stored grants are not up to date yet");
        }
        self.announce_task_grants();
    }

    #[must_use]
    pub const fn node_id(&self) -> &NodeId {
        &self.node_id
    }

    #[must_use]
    pub fn client(&self, channel: &PublicKey) -> Option<Client> {
        self.clients.by_key(channel)
    }

    pub fn register(&self, client: &ClientId) -> Result<Registration, TooManyConnections> {
        self.connections.register(client)
    }

    #[must_use]
    pub fn task_grants(&self) -> watch::Receiver<TaskGrants> {
        self.task_grants.subscribe()
    }

    pub fn forget_connection(&self, id: u64) {
        self.connections.remove(id);
        self.challenges.forget_connection(id);
    }

    pub fn admit_request(&self, client: &ClientId) -> Result<Client, Refusal> {
        let client = self.enrolled(client)?;
        if !self.requests.allow(&client.id(), self.clock.boot_time()) {
            return Err(Refusal::later(
                DenyCode::DENY_CODE_RATE_LIMITED,
                Duration::from_secs(1),
            ));
        }
        self.clients.seen(&client.id(), self.clock.wall_time());
        Ok(client)
    }

    pub fn enforce(&self) {
        let now = self.clock.boot_time();
        let expired = self.grants.take_expired(now);
        let _pending = self.end_grants(expired, AuditAction::AUDIT_ACTION_EXPIRE_GRANT);
        self.desk.expire(now);
        self.recorder.flush();
        if let Err(error) = self.node_lock.store_pending() {
            tracing::error!(%error, "the lock is not stored yet");
        }
        if let Err(error) = self.standing.store_pending() {
            tracing::error!(%error, "the stored grants are not up to date yet");
        }
        if let Err(error) = self.clients.store_pending() {
            tracing::error!(%error, "the client list is not stored yet");
        }
        self.metrics.levels(Levels {
            grants: self.grants.list(now).len(),
            streams: self.connections.streams(),
            connections: self.connections.total(),
            clients: self.clients.list().len(),
            locked: self.node_lock.is_locked(),
            config_valid: self.config.is_valid(),
            audit_writable: self.recorder.trail().is_writable(),
        });
    }

    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.config.is_valid() && self.recorder.trail().is_writable()
    }

    fn enrolled(&self, id: &ClientId) -> Result<Client, Refusal> {
        self.clients
            .get(id)
            .ok_or_else(|| DenyCode::DENY_CODE_NOT_ENROLLED.into())
    }

    fn event(&self, action: AuditAction, client: Option<&Client>) -> AuditEvent {
        AuditEvent {
            client: client.map(Client::id),
            client_name: client.map(|client| client.name.clone()),
            ..AuditEvent::new(self.clock.wall_time(), action, Ok(()))
        }
    }

    fn name_of(&self, id: &ClientId) -> Option<String> {
        self.clients.get(id).map(|client| client.name)
    }
}
