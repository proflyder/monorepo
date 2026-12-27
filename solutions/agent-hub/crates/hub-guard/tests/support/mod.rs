#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_guard::access::Access;
use hub_guard::channel::{ChannelAcceptor, HandshakeFailed, Secured};
use hub_guard::config::{ConfigError, ConfigSource, NodeConfig};
use hub_guard::control::{Command, ControlClient, EnrolmentStep, Reply, RoleName};
use hub_guard::service::{Guard, Settings, StartError, System, initialise};
use hub_identity::account::{Account, own_account};
use hub_identity::attestation::{AttestationError, AttestationVerifier, KeyClaim};
use hub_identity::entropy::SystemEntropy;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::client_frame::Request;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::channel::{
    ApprovalAccepted, ApprovalKey, Attestation, AttestationFormat, Challenge, ChallengeRequest,
    ClientFrame, DenyCode, Enrol, GetNodeStatus, GrantAction, GuardFrame, NodeStatus, OpenApp,
    PrepareEnrolment, Role, SignedEnvelope,
};
use hub_protocol::contract::{CHANNEL_VERSIONS, GRANT_PAYLOAD_TYPE};
use hub_protocol::enrolment::{EnrolmentKeys, Invite};
use hub_protocol::frame;
use hub_protocol::key::{AppId, ClientId, NodeId, PublicKey};
use hub_testing::{
    ManualClock, MemoryApps, MemoryRelay, PrivateDirectory, TestApproval, memory_tunnel, signer,
};
use hub_transport::{ByteStream, RelayDialer as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

pub const HOUR: u32 = 3600;
pub const PATIENCE: Duration = Duration::from_secs(5);
pub const APP: &str = "terminal";
pub const TASKS: &str = "tasks";

pub struct FakeHandshake;

impl<S: ByteStream> ChannelAcceptor<S> for FakeHandshake {
    type Stream = S;

    async fn accept(&self, mut raw: S) -> Result<Secured<S>, HandshakeFailed> {
        let mut hello = [0; 2];
        raw.read_exact(&mut hello)
            .await
            .map_err(|_| HandshakeFailed)?;
        let [seed, exporter] = hello;
        if seed == 0 {
            return Err(HandshakeFailed);
        }
        Ok(Secured {
            stream: raw,
            peer: signer(seed).public_key().clone(),
            exporter: [exporter; 32],
        })
    }
}

pub struct FakeAttestation;

impl AttestationVerifier for FakeAttestation {
    fn verify(
        &self,
        attestation: &Attestation,
        claim: &KeyClaim<'_>,
    ) -> Result<(), AttestationError> {
        if attestation.certificates == [claim.challenge.to_vec()] {
            Ok(())
        } else {
            Err(AttestationError::Refused)
        }
    }
}

#[derive(Clone)]
pub struct EditableConfig(pub Arc<Mutex<String>>);

impl EditableConfig {
    pub fn set(&self, text: &str) {
        text.clone_into(&mut self.0.lock().expect("configuration"));
    }

    pub fn change(&self, from: &str, to: &str) {
        let mut text = self.0.lock().expect("configuration");
        assert!(text.contains(from), "{from}");
        *text = text.replace(from, to);
    }
}

impl ConfigSource for EditableConfig {
    fn read(&self) -> Result<NodeConfig, ConfigError> {
        NodeConfig::parse(self.0.lock().expect("configuration").as_bytes())
    }
}

pub struct TestNode {
    pub directory: PrivateDirectory,
    pub clock: Arc<ManualClock>,
    pub config: EditableConfig,
    pub access: Arc<Access>,
    pub node_key: PublicKey,
    pub apps: SharedApps,
    pub relay: MemoryRelay,
    pub account: Account,
    stop: Option<oneshot::Sender<()>>,
    running: JoinHandle<Result<(), StartError>>,
}

#[derive(Clone, Default)]
pub struct SharedApps(pub Arc<MemoryApps>);

impl hub_guard::AppDialer for SharedApps {
    type Stream = DuplexStream;

    async fn dial(&self, app: &AppId) -> Result<DuplexStream, hub_guard::DialError> {
        self.0.dial(app).await
    }
}

pub fn app(name: &str) -> AppId {
    AppId::parse(name).expect("app")
}

#[cfg(unix)]
fn adapter_account(directory: &Path) -> String {
    use std::os::unix::fs::MetadataExt as _;

    let owner = std::fs::metadata(directory).expect("metadata");
    format!("uid: {}, gid: {}, ", owner.uid(), owner.gid())
}

#[cfg(windows)]
const fn adapter_account(_directory: &Path) -> &'static str {
    ""
}

pub fn default_config(directory: &Path) -> String {
    let account = adapter_account(directory);
    format!(
        "
node_name: lab
relay_address: 192.0.2.10:7443
relay_key: abababababababababababababababababababababababababababababababab
client_relay_address: relay.example.com:7444
apps:
  terminal:
    connect: tcp:127.0.0.1:8080
    max_duration_s: {{owner: 28800, viewer: 3600}}
  tasks:
    adapter: {{{account}modes: [signals, tasks]}}
    assistant: until_revoked
"
    )
}

impl TestNode {
    pub async fn start() -> Self {
        let directory = PrivateDirectory::new();
        initialise(directory.path(), &SystemEntropy).expect("initialised");
        Self::start_in(directory, Arc::new(ManualClock::default()), None, None)
            .await
            .expect("guard")
    }

    pub async fn start_with_metrics(address: SocketAddr) -> Self {
        let node = Self::start().await;
        node.restart_with(Some(address)).await.expect("guard")
    }

    pub async fn start_in(
        directory: PrivateDirectory,
        clock: Arc<ManualClock>,
        config: Option<EditableConfig>,
        metrics_listen: Option<SocketAddr>,
    ) -> Result<Self, StartError> {
        let account = own_account().expect("account");
        let config = config.unwrap_or_else(|| {
            EditableConfig(Arc::new(Mutex::new(default_config(directory.path()))))
        });
        let guard = Guard::open(
            Settings {
                state: directory.path().to_owned(),
                control_socket: control_socket(directory.path()),
                adapters: directory.path().to_owned(),
                administrator: account,
                metrics_listen,
            },
            System {
                clock: clock.clone(),
                entropy: Arc::new(SystemEntropy),
                attestation: Arc::new(FakeAttestation),
                config: Arc::new(config.clone()),
            },
        )?;
        let access = guard.access.clone();
        let node_key = guard.node_key().public_key().clone();
        let (tunnel, relay) = memory_tunnel(access.node_id().clone());
        let apps = SharedApps::default();
        let (stop, stopped) = oneshot::channel();
        let (ready, is_ready) = oneshot::channel();
        let ready = move || ready.send(()).expect("waited for");
        let running = tokio::spawn(
            guard.run(tunnel, FakeHandshake, apps.clone(), ready, async {
                let _ = stopped.await;
            }),
        );
        is_ready.await.expect("ready");
        Ok(Self {
            directory,
            clock,
            config,
            access,
            node_key,
            apps,
            relay,
            account,
            stop: Some(stop),
            running,
        })
    }

    pub async fn restart(self) -> Result<Self, StartError> {
        self.restart_with(None).await
    }

    pub async fn restart_with(
        mut self,
        metrics_listen: Option<SocketAddr>,
    ) -> Result<Self, StartError> {
        self.stop.take().expect("running").send(()).expect("stop");
        self.running.await.expect("joined").expect("stopped");
        drop(self.access);
        Self::start_in(
            self.directory,
            self.clock,
            Some(self.config),
            metrics_listen,
        )
        .await
    }

    pub async fn control(&self) -> ControlClient {
        ControlClient::connect(&control_socket(self.directory.path()))
            .await
            .expect("control socket")
    }

    pub async fn command(&self, command: Command) -> Reply {
        self.control().await.call(&command).await.expect("reply")
    }

    pub async fn refused_command(&self, command: Command) -> String {
        self.control()
            .await
            .call(&command)
            .await
            .expect_err("refused")
            .to_string()
    }

    pub fn start_app(&self) -> mpsc::UnboundedReceiver<DuplexStream> {
        self.apps.0.start(app(APP))
    }

    pub fn cut_relay(&mut self) {
        let (_, unused) = memory_tunnel(node_id(self));
        self.relay = unused;
    }

    pub fn log_file(&self) -> PathBuf {
        self.directory
            .path()
            .join("audit/audit-00000000000000000001.jsonl")
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.log_file()).expect("log")
    }

    pub fn break_log(&self) {
        let broken = self.log() + "x";
        std::fs::write(self.log_file(), broken).expect("log");
    }

    pub async fn connect(&self, seed: u8, exporter: u8) -> TestChannel {
        let mut stream = self
            .relay
            .dial(self.access.node_id())
            .await
            .expect("stream");
        stream.write_all(&[seed, exporter]).await.expect("hello");
        TestChannel::new(stream, seed, exporter)
    }

    pub async fn invite(&self, command: &Command) -> (ControlClient, Invite) {
        let mut control = self.control().await;
        let reply = control.call(command).await.expect("invite");
        let Reply::Enrolment(EnrolmentStep::Invite { text, .. }) = reply else {
            panic!("{reply:?}");
        };
        (control, Invite::parse(&text).expect("invite"))
    }

    pub async fn enrol(&self, device: &Device) -> TestChannel {
        let (control, invite) = self.invite(&device.enrol_command()).await;
        let mut channel = self.connect(device.seed, device.seed).await;
        self.prepare(&mut channel, device).await;
        channel.send(device.enrol_request(&invite.secret)).await;
        confirm(control).await;
        let response = channel.receive().await;
        assert!(matches!(response, Response::Enrolled(_)), "{response:?}");
        channel
    }

    pub async fn prepare(&self, channel: &mut TestChannel, device: &Device) -> String {
        channel.prepare(&self.node_key, device).await
    }

    pub async fn enrol_is_refused(&self, device: &Device) {
        let (mut control, invite) = self.invite(&device.enrol_command()).await;
        let mut channel = self.connect(device.seed, device.seed).await;
        self.prepare(&mut channel, device).await;
        channel.send(device.enrol_request(&invite.secret)).await;
        control.receive().await.expect("candidate");
        assert!(control.call(&Command::Confirm).await.is_err());
        assert_eq!(
            denied(&channel.receive().await),
            DenyCode::DENY_CODE_ENROLMENT_REFUSED
        );
    }
}

pub fn commit(keys: &EnrolmentKeys<'_>) -> PrepareEnrolment {
    PrepareEnrolment {
        key_commitment: keys.commitment().to_vec(),
        ..PrepareEnrolment::default()
    }
}

#[cfg(unix)]
pub fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;

    let metadata = std::fs::metadata(path).expect("socket");
    metadata.permissions().mode() & 0o777
}

#[cfg(unix)]
pub const fn another_account(account: Account) -> Account {
    account + 1
}

#[cfg(windows)]
pub const fn another_account(_account: Account) -> Account {
    hub_identity::account::ADMINISTRATOR
}

pub fn control_socket(directory: &Path) -> PathBuf {
    directory.join("control.sock")
}

pub async fn confirm(mut control: ControlClient) -> String {
    let reply = control.receive().await.expect("candidate");
    let Reply::Enrolment(EnrolmentStep::Candidate { code, .. }) = reply else {
        panic!("{reply:?}");
    };
    let reply = control.call(&Command::Confirm).await.expect("finished");
    assert!(
        matches!(reply, Reply::Enrolment(EnrolmentStep::Finished { .. })),
        "{reply:?}"
    );
    code
}

pub fn attestation(secret: &[u8; 16]) -> Attestation {
    Attestation {
        format: AttestationFormat::ATTESTATION_FORMAT_ANDROID_KEY.into(),
        certificates: vec![hub_protocol::enrolment::attestation_challenge(secret).to_vec()],
        ..Attestation::default()
    }
}

#[derive(Clone)]
pub struct Device {
    pub seed: u8,
    pub name: &'static str,
    pub role: RoleName,
    pub app: &'static str,
    pub approval: Option<TestApproval>,
}

pub fn phone() -> Device {
    Device {
        seed: 1,
        name: "phone",
        role: RoleName::Owner,
        app: APP,
        approval: Some(TestApproval::ecdsa(101)),
    }
}

pub fn laptop() -> Device {
    Device {
        seed: 2,
        name: "laptop",
        role: RoleName::Owner,
        app: APP,
        approval: Some(TestApproval::webauthn(102)),
    }
}

pub fn viewer() -> Device {
    Device {
        seed: 3,
        name: "viewer",
        role: RoleName::Viewer,
        app: APP,
        approval: Some(TestApproval::ecdsa(103)),
    }
}

pub fn assistant() -> Device {
    Device {
        seed: 4,
        name: "assistant",
        role: RoleName::Assistant,
        app: TASKS,
        approval: None,
    }
}

impl Device {
    pub fn id(&self) -> ClientId {
        ClientId::from(signer(self.seed).public_key().digest())
    }

    pub fn enrol_command(&self) -> Command {
        Command::Enrol {
            name: self.name.to_owned(),
            role: self.role,
            apps: vec![self.app.to_owned()],
            require_attestation: self.approval.is_some(),
        }
    }

    pub fn approval_message(&self) -> Option<ApprovalKey> {
        use hub_identity::signer::ApprovalSigner as _;
        self.approval.as_ref().map(|key| key.key().to_message())
    }

    pub fn approval_key(&self) -> Option<PublicKey> {
        let message = self.approval_message()?;
        let key = hub_identity::approval::ApprovalKey::from_message(&message).expect("key");
        Some(key.public_key().clone())
    }

    pub fn enrol_request(&self, secret: &[u8; 16]) -> Enrol {
        let proof = self.approval.is_some().then(|| attestation(secret));
        Enrol {
            secret: secret.to_vec(),
            approval_key: self.approval_message().into(),
            channel_attestation: proof.clone().into(),
            approval_attestation: proof.into(),
            ..Enrol::default()
        }
    }

    pub fn wish(&self, action: GrantAction, duration_s: u32) -> ChallengeRequest {
        ChallengeRequest {
            action: action.into(),
            target_client_id: self.id().to_string(),
            app_id: self.app.to_owned(),
            duration_s,
            ..ChallengeRequest::default()
        }
    }

    pub fn open(&self, duration_s: u32) -> ChallengeRequest {
        self.wish(GrantAction::GRANT_ACTION_OPEN, duration_s)
    }

    pub fn open_until_revoked(&self) -> ChallengeRequest {
        ChallengeRequest {
            until_revoked: true,
            ..self.open(0)
        }
    }

    pub fn sign(&self, challenge: &Challenge) -> SignedEnvelope {
        self.approval
            .as_ref()
            .expect("approval key")
            .sign(GRANT_PAYLOAD_TYPE, &challenge.statement)
            .expect("signed")
    }
}

pub struct TestChannel<S = DuplexStream> {
    pub stream: S,
    pub seed: u8,
    pub exporter: u8,
    last_request: u64,
}

impl<S: ByteStream> TestChannel<S> {
    pub const fn new(stream: S, seed: u8, exporter: u8) -> Self {
        Self {
            stream,
            seed,
            exporter,
            last_request: 0,
        }
    }

    pub async fn send(&mut self, request: impl Into<Request>) {
        self.send_with(request, b"").await;
    }

    pub async fn send_with(&mut self, request: impl Into<Request>, early: &[u8]) {
        self.last_request += 1;
        let frame = ClientFrame {
            versions: hub_protocol::common::VersionRange::from(CHANNEL_VERSIONS).into(),
            request_id: self.last_request,
            request: Some(request.into()),
            ..ClientFrame::default()
        };
        let mut bytes = frame::encode(&frame).expect("frame");
        bytes.extend_from_slice(early);
        self.stream.write_all(&bytes).await.expect("write");
    }

    pub async fn send_frame(&mut self, message: &ClientFrame) {
        let bytes = frame::encode(message).expect("frame");
        self.stream.write_all(&bytes).await.expect("write");
    }

    pub async fn receive_frame(&mut self) -> Option<GuardFrame> {
        timeout(PATIENCE, async {
            let mut prefix = [0; 4];
            self.stream.read_exact(&mut prefix).await.ok()?;
            let length = usize::try_from(u32::from_be_bytes(prefix)).expect("length");
            let mut body = vec![0; length];
            self.stream.read_exact(&mut body).await.ok()?;
            Some(frame::decode_body(&body).expect("message"))
        })
        .await
        .expect("an answer in time")
    }

    pub async fn receive(&mut self) -> Response {
        let frame = self.receive_frame().await.expect("frame");
        assert_eq!(frame.request_id, self.last_request);
        frame.response.expect("response")
    }

    pub async fn ask(&mut self, request: impl Into<Request>) -> Response {
        self.send(request).await;
        self.receive().await
    }

    pub async fn refused(&mut self, request: impl Into<Request>) -> DenyCode {
        denied(&self.ask(request).await)
    }

    pub async fn prepare(&mut self, node: &PublicKey, device: &Device) -> String {
        let channel = signer(self.seed).public_key().clone();
        let approval = device.approval_key();
        let keys = EnrolmentKeys {
            node,
            channel: &channel,
            approval: approval.as_ref(),
        };
        match self.ask(commit(&keys)).await {
            Response::EnrolmentPrepared(prepared) => {
                keys.confirmation_code(&prepared.nonce.try_into().expect("nonce"))
            }
            response => panic!("{response:?}"),
        }
    }

    pub async fn challenge(&mut self, request: ChallengeRequest) -> Challenge {
        match self.ask(request).await {
            Response::Challenge(challenge) => *challenge,
            response => panic!("{response:?}"),
        }
    }

    pub async fn approve(&mut self, by: &Device, wish: ChallengeRequest) -> ApprovalAccepted {
        let challenge = self.challenge(wish).await;
        match self.ask(by.sign(&challenge)).await {
            Response::ApprovalAccepted(accepted) => *accepted,
            response => panic!("{response:?}"),
        }
    }

    pub async fn status(&mut self) -> NodeStatus {
        match self.ask(GetNodeStatus::default()).await {
            Response::NodeStatus(status) => *status,
            response => panic!("{response:?}"),
        }
    }

    pub async fn is_closed(&mut self) -> bool {
        let mut byte = [0; 1];
        let read = timeout(PATIENCE, self.stream.read(&mut byte)).await;
        matches!(read, Ok(Ok(0) | Err(_)))
    }
}

pub fn denied(response: &Response) -> DenyCode {
    match response {
        Response::Denied(denied) => denied.code.as_known().expect("known code"),
        response => panic!("{response:?}"),
    }
}

pub fn open_app(name: &str) -> OpenApp {
    OpenApp {
        app_id: name.to_owned(),
        ..OpenApp::default()
    }
}

pub fn node_id(node: &TestNode) -> NodeId {
    node.access.node_id().clone()
}

pub fn role(status: &NodeStatus) -> Role {
    status.role.as_known().expect("role")
}
