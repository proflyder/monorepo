use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use hub_guard::config::{ConfigError, ConfigSource, NodeConfig};
use hub_guard::control::{Command, ControlClient, EnrolmentStep, Reply};
use hub_guard::platform::SystemClock;
use hub_guard::relay::store_join_token;
use hub_guard::service::{Guard, Settings, StartError, System, initialise};
use hub_identity::attestation::{HardwareAttestation, RevocationFile};
use hub_identity::entropy::SystemEntropy;
use hub_identity::file::Trusted;
use hub_identity::node_key::FileNodeKey;
use hub_identity::signer::Signer as _;
use hub_protocol::channel::guard_frame::Response;
use hub_protocol::enrolment::Invite;
use hub_protocol::key::{KeyDigest, NodeId};
use hub_protocol::port::{BootTime, Clock};
use hub_testing::ManualClock;
use hub_transport::ByteStream;
use hub_transport::join_token::JoinToken;
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::app::RecordingApp;
use crate::client::{Channel, Device};
use crate::relay::{RelayProcess, relay_key};
use crate::{PATIENCE, eventually, in_time};

const STOP_LIMIT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum NodeClock {
    System(SystemClock),
    Manual(ManualClock),
}

impl NodeClock {
    #[must_use]
    pub fn manual() -> Self {
        Self::Manual(ManualClock::default())
    }

    pub fn advance(&self, duration: Duration) {
        self.by_hand().advance(duration);
    }

    pub fn set_wall_time(&self, time: SystemTime) {
        self.by_hand().set_wall_time(time);
    }

    fn by_hand(&self) -> &ManualClock {
        match self {
            Self::Manual(clock) => clock,
            Self::System(_) => panic!("the system clock is not set by a test"),
        }
    }
}

impl Clock for NodeClock {
    fn boot_time(&self) -> BootTime {
        match self {
            Self::System(clock) => clock.boot_time(),
            Self::Manual(clock) => clock.boot_time(),
        }
    }

    fn wall_time(&self) -> SystemTime {
        match self {
            Self::System(clock) => clock.wall_time(),
            Self::Manual(clock) => clock.wall_time(),
        }
    }
}

#[derive(Clone)]
pub struct EditableConfig(Arc<Mutex<String>>);

impl EditableConfig {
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

#[derive(Clone, Copy, Debug)]
pub struct Addresses {
    pub nodes: std::net::SocketAddr,
    pub clients: std::net::SocketAddr,
}

impl From<&RelayProcess> for Addresses {
    fn from(relay: &RelayProcess) -> Self {
        Self {
            nodes: relay.ports.nodes,
            clients: relay.ports.clients,
        }
    }
}

pub struct NodeSetup {
    pub relay: Addresses,
    pub token: JoinToken,
    pub clock: NodeClock,
    pub adapter_user_offset: u32,
}

struct Running {
    runtime: Runtime,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<(), StartError>>,
}

pub struct TestNode {
    pub app: RecordingApp,
    pub other_app: RecordingApp,
    pub clock: Arc<NodeClock>,
    pub config: EditableConfig,
    pub key: KeyDigest,
    pub administrator_offset: u32,
    relay: Addresses,
    folder: TempDir,
    running: Option<Running>,
}

impl TestNode {
    pub async fn join(relay: &RelayProcess, app: RecordingApp, clock: NodeClock) -> Self {
        let node = Self::start(
            NodeSetup {
                relay: relay.into(),
                token: relay.token().await,
                clock,
                adapter_user_offset: 0,
            },
            app,
        )
        .await;
        node.until_online().await;
        node
    }

    pub async fn start(setup: NodeSetup, app: RecordingApp) -> Self {
        let folder = tempfile::Builder::new()
            .prefix("hub")
            .tempdir_in("/tmp")
            .expect("folder");
        let key: FileNodeKey = initialise(folder.path(), &SystemEntropy).expect("initialised");
        store_join_token(folder.path(), &setup.token.to_text()).expect("token");
        let other_app = RecordingApp::start(crate::app::Manner::Echo).await;
        let owner = std::fs::metadata(folder.path()).expect("metadata");
        let config = format!(
            "
node_name: lab
relay_address: {}
relay_key: {}
client_relay_address: {}
apps:
  terminal:
    connect: tcp:{}
    max_duration_s: {{owner: 28800, viewer: 3600}}
  notes:
    connect: tcp:{}
    max_duration_s: {{owner: 600}}
  tasks:
    adapter: {{uid: {}, gid: {}, modes: [signals, tasks]}}
    assistant: until_revoked
",
            setup.relay.nodes,
            hex::encode(relay_key().as_bytes()),
            setup.relay.clients,
            app.address,
            other_app.address,
            owner.uid() + setup.adapter_user_offset,
            owner.gid(),
        );
        let mut node = Self {
            app,
            other_app,
            clock: Arc::new(setup.clock),
            config: EditableConfig(Arc::new(Mutex::new(config))),
            key: key.public_key().digest(),
            administrator_offset: 0,
            relay: setup.relay,
            folder,
            running: None,
        };
        node.run().await.expect("guard");
        node
    }

    fn open(&self) -> Result<Guard, StartError> {
        let user = std::fs::metadata(self.folder()).expect("metadata").uid();
        Guard::open(
            Settings {
                state: self.folder().to_owned(),
                control_socket: self.control_socket(),
                adapters: self.folder().to_owned(),
                administrator: user + self.administrator_offset,
                metrics_listen: None,
            },
            System {
                clock: self.clock.clone(),
                entropy: Arc::new(SystemEntropy),
                attestation: Arc::new(HardwareAttestation::pinned(Arc::new(RevocationFile {
                    path: self.folder().join("revocations.json"),
                    owner: Trusted::User(user),
                }))),
                config: Arc::new(self.config.clone()),
            },
        )
    }

    pub async fn run(&mut self) -> Result<(), StartError> {
        let mut opened = self.open();
        eventually("the state is free", STOP_LIMIT, async || {
            let taken = matches!(opened, Err(StartError::Running));
            if taken {
                opened = self.open();
            }
            !taken
        })
        .await;
        let guard = opened?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let (stop, stopped) = oneshot::channel();
        let (ready, is_ready) = oneshot::channel();
        let serving = runtime.spawn(guard.serve(
            self.clock.clone(),
            move || ready.send(()).expect("waited for"),
            async {
                let _ = stopped.await;
            },
        ));
        in_time("the guard is ready", is_ready)
            .await
            .expect("ready");
        self.running = Some(Running {
            runtime,
            stop,
            serving,
        });
        Ok(())
    }

    #[must_use]
    pub fn folder(&self) -> &Path {
        self.folder.path()
    }

    fn control_socket(&self) -> PathBuf {
        self.folder().join("control.sock")
    }

    #[must_use]
    pub fn id(&self) -> NodeId {
        self.key.into()
    }

    pub async fn until_online(&self) {
        let token = self.folder().join("join-token");
        eventually("the node is online", PATIENCE, async || !token.exists()).await;
    }

    pub async fn stop(&mut self) {
        let Running {
            runtime,
            stop,
            serving,
        } = self.running.take().expect("a running guard");
        stop.send(()).expect("running");
        let served = in_time("the guard ends", serving).await;
        served.expect("joined").expect("served");
        end(runtime).await;
    }

    pub async fn crash(&mut self) {
        end(self.running.take().expect("a running guard").runtime).await;
    }

    pub async fn control(&self) -> ControlClient {
        ControlClient::connect(&self.control_socket())
            .await
            .expect("control socket")
    }

    pub async fn command(&self, command: Command) -> Reply {
        self.control().await.call(&command).await.expect("reply")
    }

    pub async fn open_grants(&self) -> usize {
        match self.command(Command::Grants).await {
            Reply::Grants(grants) => grants.len(),
            reply => panic!("{reply:?}"),
        }
    }

    pub async fn clients(&self) -> Vec<String> {
        match self.command(Command::Clients).await {
            Reply::Clients(clients) => clients.into_iter().map(|client| client.id).collect(),
            reply => panic!("{reply:?}"),
        }
    }

    pub async fn invite(&self, device: &Device) -> (ControlClient, Invite) {
        let mut control = self.control().await;
        let reply = control.call(&device.enrol_command()).await.expect("invite");
        let Reply::Enrolment(EnrolmentStep::Invite { text, .. }) = reply else {
            panic!("{reply:?}");
        };
        (control, Invite::parse(&text).expect("invite"))
    }

    pub async fn dial(&self, device: &Device) -> Channel<TcpStream> {
        device.dial(self.relay.clients, self.key).await
    }

    pub async fn try_dial(&self, device: &Device) -> Option<Channel<TcpStream>> {
        device.try_dial(self.relay.clients, self.key).await
    }

    pub async fn enrol(&self, device: &Device) -> Channel<TcpStream> {
        let channel = self.dial(device).await;
        self.enrol_on(device, channel).await
    }

    pub async fn enrol_on<S: ByteStream>(
        &self,
        device: &Device,
        mut channel: Channel<S>,
    ) -> Channel<S> {
        let (mut control, invite) = self.invite(device).await;
        let shown = channel.prepare(device).await;
        channel.send(device.enrol_request(&invite.secret)).await;
        let candidate = control.receive().await.expect("candidate");
        assert!(matches!(
            candidate,
            Reply::Enrolment(EnrolmentStep::Candidate { code, .. }) if code == shown
        ));
        control.call(&Command::Confirm).await.expect("confirmed");
        let answer = channel.receive().await;
        assert!(matches!(answer, Response::Enrolled(_)), "{answer:?}");
        channel
    }

    #[must_use]
    pub fn audit(&self) -> String {
        let files = std::fs::read_dir(self.folder().join("audit")).expect("audit");
        files
            .map(|file| std::fs::read_to_string(file.expect("file").path()).expect("records"))
            .collect()
    }
}

async fn end(runtime: Runtime) {
    tokio::task::spawn_blocking(move || runtime.shutdown_timeout(STOP_LIMIT))
        .await
        .expect("ended");
}

impl Drop for TestNode {
    fn drop(&mut self) {
        if let Some(running) = self.running.take() {
            running.runtime.shutdown_background();
        }
    }
}
