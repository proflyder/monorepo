#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hub_connector::agent::Agent;
use hub_connector::approval::{Consent, Prompt};
use hub_connector::channels::{Channels, Endpoint, TcpDialers};
use hub_connector::forward::{Forwarder, LoopbackBinder, Observer, Refusal, Route};
use hub_connector::keys::ClientKeys;
use hub_connector::registry::{Alias, AppRoute, Node, Registry, RegistryStore};
use hub_connector::toolkit::Toolkit;
use hub_connector::{Owner, OwnerCheck};
use hub_identity::approval::{ApprovalKey, verify};
use hub_identity::signer::{ApprovalSigner as _, KeyStore, Signer as _, SignerError};
use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    AppState, AppStatus, ApprovalAccepted, ApprovalKeyReplaced, AuditAction, Challenge,
    ChallengeRequest, ClientFrame, ClientList, ClockFault, CloseGrantResult, Denied, DenyCode,
    Enrolled, EnrolledClient, EnrolmentPrepared, Grant, GrantAction, GrantList, GuardFrame,
    HistoryEntry, HistoryPage, LockResult, NodeStatus, Opened, Role, SignedEnvelope,
};
use hub_protocol::common;
use hub_protocol::contract::CHANNEL_VERSIONS;
use hub_protocol::enrolment::{EnrolmentKeys, Invite};
use hub_protocol::key::{AppId, ClientId, NodeId, PublicKey};
use hub_protocol::statement::GrantTerms;
use hub_testing::{FixedOwner, TestApproval, TestSigner, signer};
use hub_transport::ByteStream;
use hub_transport::channel::ChannelAcceptor;
use hub_transport::framed::Framed;
use hub_transport::tls::{AnyKey, TlsIdentity};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout_at};

pub const CLIENT: u8 = 12;
pub const APPROVAL: u8 = 13;
pub const SECRET: [u8; 16] = [0x42; 16];
pub const NONCE: [u8; 32] = [0x24; 32];
pub const PATIENCE: Duration = Duration::from_secs(10);
pub const HOLD: Duration = Duration::from_secs(8);

pub fn app() -> AppId {
    AppId::parse("terminal").expect("application")
}

pub fn alias(name: &str) -> Alias {
    Alias::parse(name).expect("alias")
}

pub fn client() -> ClientId {
    signer(CLIENT).public_key().digest().into()
}

#[derive(Default)]
struct Guarded {
    approvals: HashMap<ClientId, ApprovalKey>,
    grants: HashMap<(ClientId, String), Instant>,
    codes: Vec<String>,
    received: Vec<u8>,
}

pub struct FakeNode {
    key: TestSigner,
    acceptor: ChannelAcceptor,
    state: Mutex<Guarded>,
    pub apps: Mutex<Vec<String>>,
    pub locked: AtomicBool,
    pub invite_open: AtomicBool,
    pub forged_duration: AtomicBool,
    pub role: Mutex<Role>,
    pub connections: AtomicUsize,
}

struct Peer {
    key: PublicKey,
    id: ClientId,
    exporter: [u8; 32],
    issued: Option<Vec<u8>>,
    commitment: Vec<u8>,
}

impl FakeNode {
    pub fn new(seed: u8) -> Arc<Self> {
        let key = signer(seed);
        let identity = TlsIdentity::new(Arc::new(key.clone())).expect("identity");
        Arc::new(Self {
            key,
            acceptor: ChannelAcceptor::new(&identity, Arc::new(AnyKey)).expect("acceptor"),
            state: Mutex::default(),
            apps: Mutex::new(vec!["terminal".to_owned()]),
            locked: AtomicBool::new(false),
            invite_open: AtomicBool::new(true),
            forged_duration: AtomicBool::new(false),
            role: Mutex::new(Role::ROLE_OWNER),
            connections: AtomicUsize::new(0),
        })
    }

    pub fn enrolled(seed: u8) -> Arc<Self> {
        let node = Self::new(seed);
        node.state()
            .approvals
            .insert(client(), TestApproval::webauthn(APPROVAL).key().clone());
        node
    }

    fn state(&self) -> MutexGuard<'_, Guarded> {
        self.state.lock().expect("state")
    }

    pub fn grant(&self, duration: Duration) {
        let key = (client(), app().to_string());
        self.state().grants.insert(key, Instant::now() + duration);
    }

    pub fn has_grant(&self) -> bool {
        self.deadline(&client(), app().as_str()).is_some()
    }

    fn deadline(&self, client: &ClientId, app: &str) -> Option<Instant> {
        let key = (client.clone(), app.to_owned());
        let deadline = self.state().grants.get(&key).copied();
        deadline.filter(|deadline| *deadline > Instant::now())
    }

    pub fn received(&self) -> Vec<u8> {
        self.state().received.clone()
    }

    pub fn codes(&self) -> Vec<String> {
        self.state().codes.clone()
    }

    pub fn endpoint(&self, relay: SocketAddr) -> Endpoint {
        Endpoint {
            node_key: self.key.public_key().digest(),
            relay_address: relay.to_string(),
        }
    }

    pub fn invite(&self, relay: SocketAddr) -> String {
        Invite {
            node_key: self.key.public_key().digest(),
            relay_address: relay.to_string(),
            secret: SECRET,
        }
        .to_text()
    }

    pub async fn listen(self: &Arc<Self>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let node = self.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                node.accept(stream);
            }
        });
        address
    }

    pub fn accept(self: &Arc<Self>, stream: impl ByteStream) {
        self.connections.fetch_add(1, Ordering::SeqCst);
        let node = self.clone();
        tokio::spawn(async move { node.serve(stream).await });
    }

    async fn serve(&self, stream: impl ByteStream) -> Option<()> {
        let secured = self.acceptor.accept(stream).await.ok()?;
        let mut peer = Peer {
            key: secured.peer_key().clone(),
            id: secured.peer_key().digest().into(),
            exporter: *secured.exporter(),
            issued: None,
            commitment: Vec::new(),
        };
        let mut framed = Framed::new(secured);
        loop {
            let frame: ClientFrame = framed.read().await.ok()?;
            let request = frame.request?;
            let opening = match &request {
                Request::OpenApp(open) => self.deadline(&peer.id, &open.app_id),
                _ => None,
            };
            let response = self.answer(&mut peer, request).unwrap_or_else(denied);
            let answer = GuardFrame {
                version: common::VersionRange::from(CHANNEL_VERSIONS).max,
                request_id: frame.request_id,
                response: Some(response),
                ..GuardFrame::default()
            };
            framed.write(&answer).await.ok()?;
            if let Some(deadline) = opening {
                let (stream, early) = framed.into_parts();
                self.state().received.extend_from_slice(&early);
                let _expired = timeout_at(deadline, self.echo(stream)).await;
                return None;
            }
        }
    }

    async fn echo(&self, mut stream: impl ByteStream) -> io::Result<()> {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let count = stream.read(&mut buffer).await?;
            if count == 0 {
                return stream.shutdown().await;
            }
            self.state().received.extend_from_slice(&buffer[..count]);
            stream.write_all(&buffer[..count]).await?;
            stream.flush().await?;
        }
    }

    fn answer(&self, peer: &mut Peer, request: Request) -> Result<Response, DenyCode> {
        if let Request::PrepareEnrolment(prepare) = request {
            peer.commitment = prepare.key_commitment;
            return Ok(EnrolmentPrepared {
                nonce: NONCE.to_vec(),
                ..EnrolmentPrepared::default()
            }
            .into());
        }
        if let Request::Enrol(enrol) = &request {
            self.use_invite(&enrol.secret)?;
            match enrol.approval_key.as_option() {
                Some(key) => {
                    let key = ApprovalKey::from_message(key).expect("approval key");
                    self.note_approval(peer, key);
                }
                None => self.note_code(peer, None),
            }
            return Ok(Enrolled {
                client_id: peer.id.to_string(),
                client_name: "pc".to_owned(),
                role: (*self.role.lock().expect("role")).into(),
                node_name: "Work Shop".to_owned(),
                app_ids: self.apps.lock().expect("apps").clone(),
                ..Enrolled::default()
            }
            .into());
        }
        if !self.state().approvals.contains_key(&peer.id) {
            return Err(DenyCode::DENY_CODE_NOT_ENROLLED);
        }
        match request {
            Request::ReplaceApprovalKey(replace) => {
                self.use_invite(&replace.secret)?;
                let key = ApprovalKey::from_message(&replace.approval_key).expect("approval key");
                self.note_approval(peer, key);
                Ok(ApprovalKeyReplaced::default().into())
            }
            Request::OpenApp(open) => {
                let deadline = self
                    .deadline(&peer.id, &open.app_id)
                    .ok_or(DenyCode::DENY_CODE_NO_GRANT)?;
                Ok(Opened {
                    remaining_s: seconds_until(deadline),
                    ..Opened::default()
                }
                .into())
            }
            Request::Challenge(request) => Ok(self.challenge(peer, &request).into()),
            Request::Approval(envelope) => self.approve(peer, &envelope).map(Into::into),
            Request::CloseGrant(close) => {
                let key = (peer.id.clone(), close.app_id.clone());
                Ok(CloseGrantResult {
                    was_open: self.state().grants.remove(&key).is_some(),
                    ..CloseGrantResult::default()
                }
                .into())
            }
            Request::Lock(_) => {
                self.locked.store(true, Ordering::SeqCst);
                let closed = self.state().grants.drain().count();
                Ok(LockResult {
                    closed_grants: closed as u32,
                    ..LockResult::default()
                }
                .into())
            }
            Request::NodeStatus(_) => Ok(self.status().into()),
            Request::ListGrants(_) => Ok(GrantList {
                grants: self.grants(),
                ..GrantList::default()
            }
            .into()),
            Request::ListClients(_) => Ok(self.clients().into()),
            Request::ListHistory(list) => Ok(history(list.before_sequence).into()),
            _ => Err(DenyCode::DENY_CODE_REQUEST_UNSUPPORTED),
        }
    }

    fn use_invite(&self, secret: &[u8]) -> Result<(), DenyCode> {
        if secret == SECRET && self.invite_open.swap(false, Ordering::SeqCst) {
            Ok(())
        } else {
            Err(DenyCode::DENY_CODE_ENROLMENT_REFUSED)
        }
    }

    fn note_approval(&self, peer: &Peer, key: ApprovalKey) {
        self.note_code(peer, Some(key.public_key()));
        self.state().approvals.insert(peer.id.clone(), key);
    }

    fn note_code(&self, peer: &Peer, approval: Option<&PublicKey>) {
        let keys = EnrolmentKeys {
            node: self.key.public_key(),
            channel: &peer.key,
            approval,
        };
        assert_eq!(peer.commitment, keys.commitment());
        self.state().codes.push(keys.confirmation_code(&NONCE));
    }

    fn challenge(&self, peer: &mut Peer, request: &ChallengeRequest) -> Challenge {
        let action = request.action.as_known().expect("action");
        let forged = self.forged_duration.load(Ordering::SeqCst);
        let statement = GrantTerms {
            node: NodeId::from(self.key.public_key().digest()),
            client: peer.id.clone(),
            target_key: match action {
                GrantAction::GRANT_ACTION_REVOKE_CLIENT => other_client().public_key().digest(),
                _ => peer.key.digest(),
            },
            app: AppId::parse(&request.app_id).ok(),
            role: Role::ROLE_OWNER,
            action,
            duration_s: request.duration_s + u32::from(forged),
            until_revoked: request.until_revoked,
            nonce: [7; 32],
            tls_exporter: peer.exporter,
            policy_revision: 1,
        }
        .encode()
        .expect("statement");
        peer.issued = Some(statement.clone());
        Challenge {
            statement,
            expires_in_s: 60,
            ..Challenge::default()
        }
    }

    fn approve(
        &self,
        peer: &mut Peer,
        envelope: &SignedEnvelope,
    ) -> Result<ApprovalAccepted, DenyCode> {
        let issued = peer
            .issued
            .take()
            .ok_or(DenyCode::DENY_CODE_CHALLENGE_INVALID)?;
        let key = self.state().approvals[&peer.id].clone();
        let terms =
            verify(envelope, &issued, &key).map_err(|_| DenyCode::DENY_CODE_SIGNATURE_INVALID)?;
        let grant = terms.app.as_ref().map(|app| {
            let deadline = Instant::now() + Duration::from_secs(terms.duration_s.into());
            let key = (peer.id.clone(), app.to_string());
            self.state().grants.insert(key.clone(), deadline);
            show(&key, deadline)
        });
        Ok(ApprovalAccepted {
            action: terms.action.into(),
            grant: grant.into(),
            ..ApprovalAccepted::default()
        })
    }

    fn grants(&self) -> Vec<Grant> {
        let own = self.state().grants.clone();
        let foreign = (
            ClientId::from(other_client().public_key().digest()),
            "terminal".to_owned(),
        );
        let foreign = show(&foreign, Instant::now() + Duration::from_secs(9000));
        std::iter::once(foreign)
            .chain(own.iter().map(|(key, at)| show(key, *at)))
            .collect()
    }

    fn status(&self) -> NodeStatus {
        let apps = self.apps.lock().expect("apps").clone();
        NodeStatus {
            node_id: NodeId::from(self.key.public_key().digest()).to_string(),
            node_name: "Work Shop".to_owned(),
            locked: self.locked.load(Ordering::SeqCst),
            role: Role::ROLE_OWNER.into(),
            apps: apps
                .into_iter()
                .map(|app_id| AppStatus {
                    app_id,
                    state: AppState::APP_STATE_RUNNING.into(),
                    max_duration_s: 28_800,
                    ..AppStatus::default()
                })
                .collect(),
            clock_fault: ClockFault::CLOCK_FAULT_WALL_TIME.into(),
            assistant_apps: vec![AppStatus {
                app_id: "tasks".to_owned(),
                until_revoked: true,
                ..AppStatus::default()
            }],
            ..NodeStatus::default()
        }
    }

    fn clients(&self) -> ClientList {
        let clients = self
            .state()
            .approvals
            .keys()
            .map(|id| EnrolledClient {
                client_id: id.to_string(),
                name: "pc".to_owned(),
                role: Role::ROLE_OWNER.into(),
                ..EnrolledClient::default()
            })
            .collect();
        ClientList {
            clients,
            ..ClientList::default()
        }
    }
}

fn history(before_sequence: u64) -> HistoryPage {
    let entry = HistoryEntry {
        sequence: before_sequence.saturating_sub(1).max(1),
        client_name: "pc".to_owned(),
        target_client_id: ClientId::from(other_client().public_key().digest()).to_string(),
        action: AuditAction::AUDIT_ACTION_REVOKE_CLIENT.into(),
        allowed: true,
        ..HistoryEntry::default()
    };
    HistoryPage {
        entries: vec![entry],
        ..HistoryPage::default()
    }
}

pub fn other_client() -> TestSigner {
    signer(77)
}

fn show((client, app): &(ClientId, String), deadline: Instant) -> Grant {
    Grant {
        client_id: client.to_string(),
        app_id: app.clone(),
        role: Role::ROLE_OWNER.into(),
        remaining_s: seconds_until(deadline),
        ..Grant::default()
    }
}

fn seconds_until(deadline: Instant) -> u32 {
    let rest = deadline.saturating_duration_since(Instant::now());
    rest.as_secs_f64().ceil() as u32
}

fn denied(code: DenyCode) -> Response {
    Denied {
        code: code.into(),
        ..Denied::default()
    }
    .into()
}

#[derive(Clone, Default)]
pub struct Refusals(Arc<Mutex<Vec<(String, Refusal)>>>);

impl Refusals {
    pub fn all(&self) -> Vec<Refusal> {
        let refusals = self.0.lock().expect("refusals");
        refusals.iter().map(|(_, refusal)| *refusal).collect()
    }

    pub async fn first(&self) -> Refusal {
        tokio::time::timeout(PATIENCE, async {
            loop {
                if let Some(refusal) = self.all().first() {
                    return *refusal;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a refusal in time")
    }
}

impl Observer for Refusals {
    fn refused(&self, route: &Route, refusal: Refusal) {
        let mut refusals = self.0.lock().expect("refusals");
        refusals.push((route.node.to_string(), refusal));
    }
}

pub fn channels(hold: Duration) -> Arc<Channels<TcpDialers>> {
    Arc::new(Channels::new(TcpDialers, signer(CLIENT), hold).expect("channels"))
}

pub fn agent(owner: Owner, hold: Duration) -> (Agent<TcpDialers>, Refusals) {
    agent_with(Arc::new(FixedOwner(owner)), Arc::new(OneHost), hold)
}

pub struct OneHost;

impl LoopbackBinder for OneHost {
    fn bind(&self, address: SocketAddrV4) -> io::Result<std::net::TcpListener> {
        std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, address.port()))
    }
}

pub fn agent_with(
    owner: Arc<dyn OwnerCheck>,
    binder: Arc<dyn LoopbackBinder>,
    hold: Duration,
) -> (Agent<TcpDialers>, Refusals) {
    let refusals = Refusals::default();
    let observer = Arc::new(refusals.clone());
    let forwarder = Forwarder::new(channels(hold), owner, binder, observer);
    (Agent::new(forwarder), refusals)
}

pub fn node_entry(name: &str, endpoint: Endpoint, host: [u8; 4], port: u16) -> Node {
    Node {
        alias: alias(name),
        endpoint,
        host: Ipv4Addr::from(host),
        apps: vec![AppRoute { app: app(), port }],
    }
}

pub fn registry(nodes: Vec<Node>) -> Registry {
    Registry::from_nodes(nodes, 100).expect("registry")
}

pub fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("address").port()
}

pub async fn echo(stream: &mut TcpStream, payload: &[u8]) -> io::Result<()> {
    stream.write_all(payload).await?;
    let mut answer = vec![0; payload.len()];
    tokio::time::timeout(PATIENCE, stream.read_exact(&mut answer)).await??;
    assert_eq!(answer, payload);
    Ok(())
}

pub async fn is_cut(stream: &mut TcpStream) -> bool {
    let mut byte = [0; 1];
    let read = tokio::time::timeout(PATIENCE, stream.read(&mut byte)).await;
    matches!(read.expect("an end in time"), Ok(0) | Err(_))
}

pub struct Keys {
    pub approval: Mutex<Option<TestApproval>>,
}

impl KeyStore for Keys {
    type Channel = TestSigner;
    type Approval = TestApproval;

    fn channel(&self) -> Result<TestSigner, SignerError> {
        Ok(signer(CLIENT))
    }

    fn approval(&self) -> Result<TestApproval, SignerError> {
        let approval = self.approval.lock().expect("approval").clone();
        approval.ok_or(SignerError::Invalidated)
    }
}

impl ClientKeys for Keys {
    async fn create_approval(&self) -> Result<TestApproval, SignerError> {
        let seed = match self.approval() {
            Err(_) => APPROVAL,
            Ok(_) => APPROVAL + 1,
        };
        let created = TestApproval::webauthn(seed);
        *self.approval.lock().expect("approval") = Some(created.clone());
        Ok(created)
    }
}

#[derive(Default)]
pub struct Person {
    pub refuses: AtomicBool,
    pub seen: Mutex<HashSet<String>>,
}

impl Consent for Person {
    async fn confirm(&self, prompt: Prompt<'_>) -> bool {
        self.seen.lock().expect("seen").insert(prompt.to_string());
        !self.refuses.load(Ordering::SeqCst)
    }
}

pub fn toolkit(directory: &Path) -> Toolkit<Keys, Person, TcpDialers> {
    Toolkit {
        keys: Keys {
            approval: Mutex::new(None),
        },
        consent: Person::default(),
        channels: channels(Duration::from_secs(1)),
        registry: RegistryStore::open(directory).expect("store"),
    }
}
