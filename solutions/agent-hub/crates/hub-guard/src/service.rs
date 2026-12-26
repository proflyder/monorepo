use std::fs::{File, TryLockError};
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use home_runtime::Supervisor;
use hub_identity::account::Account;
use hub_identity::attestation::AttestationVerifier;
use hub_identity::entropy::Entropy;
use hub_identity::file::{
    FileError, check_private_directory, check_shared_directory, create_private_directory,
    open_append,
};
use hub_identity::node_key::{FileNodeKey, NodeKeyError};
use hub_identity::signer::Signer;
use hub_protocol::common::Signal;
use hub_protocol::port::{Clock, SignalSink, SignalUndelivered};
use hub_transport::{TransportError, Tunnel};
use tokio::net::TcpListener;
use tokio::time::{MissedTickBehavior, interval, sleep};

use crate::access::{Access, Parts};
use crate::adapter::{AdapterLinks, AdapterServers};
use crate::audit::{AuditTrail, FileAudit, LogError, Recorder};
use crate::channel::ChannelAcceptor;
use crate::config::{ConfigError, ConfigSource, LiveConfig, RelayConfig};
use crate::control::ControlServer;
use crate::dial::{AppDialer, LocalAppDialer};
use crate::metrics::Metrics;
use crate::probe;
use crate::relay::{RelayError, TUNNEL_KEY_FILE};
use crate::session::Sessions;
use crate::state::RegistryError;

const NODE_KEY_FILE: &str = "node.key";
pub const AUDIT_DIRECTORY: &str = "audit";
const INSTANCE_FILE: &str = "instance";
const ENFORCE_EVERY: Duration = Duration::from_secs(1);
const CONFIG_EVERY: Duration = Duration::from_secs(2);
const TUNNEL_PAUSE: Duration = Duration::from_secs(1);
const SHUTDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("another guard uses this state directory")]
    Running,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Key(#[from] NodeKeyError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Clients(#[from] RegistryError),
    #[error(transparent)]
    Audit(#[from] LogError),
    #[error("an adapter socket cannot be opened")]
    AdapterSocket,
    #[error(transparent)]
    Relay(#[from] RelayError),
    #[error("the metrics address {0} is not a loopback address")]
    MetricsAddress(SocketAddr),
}

pub struct Settings {
    pub state: PathBuf,
    pub control_socket: PathBuf,
    pub adapters: PathBuf,
    pub administrator: Account,
    pub metrics_listen: Option<SocketAddr>,
}

pub struct System {
    pub clock: Arc<dyn Clock>,
    pub entropy: Arc<dyn Entropy>,
    pub attestation: Arc<dyn AttestationVerifier>,
    pub config: Arc<dyn ConfigSource>,
}

pub struct Guard {
    pub access: Arc<Access>,
    settings: Settings,
    source: Arc<dyn ConfigSource>,
    config: Arc<LiveConfig>,
    metrics: Arc<Metrics>,
    node_key: Arc<FileNodeKey>,
    _instance: File,
}

struct TunnelSignals<T>(Arc<T>);

impl<T: Tunnel> SignalSink for TunnelSignals<T> {
    async fn deliver(&self, signal: Signal) -> Result<(), SignalUndelivered> {
        self.0
            .send_signal(signal)
            .await
            .map_err(|_| SignalUndelivered)
    }
}

pub fn initialise(state: &Path, entropy: &dyn Entropy) -> Result<FileNodeKey, StartError> {
    check_private_directory(state)?;
    match create_private_directory(&state.join(AUDIT_DIRECTORY)) {
        Ok(()) | Err(FileError::Exists(_)) => {}
        Err(error) => return Err(error.into()),
    }
    match FileNodeKey::create(&state.join(TUNNEL_KEY_FILE), entropy) {
        Ok(_) | Err(NodeKeyError::File(FileError::Exists(_))) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(FileNodeKey::create(&state.join(NODE_KEY_FILE), entropy)?)
}

impl Guard {
    pub fn open(settings: Settings, system: System) -> Result<Self, StartError> {
        if let Some(address) = settings.metrics_listen.filter(|it| !it.ip().is_loopback()) {
            return Err(StartError::MetricsAddress(address));
        }
        check_private_directory(&settings.state)?;
        let instance = claim_instance(&settings.state)?;
        check_shared_directory(&settings.adapters)?;
        let audit = settings.state.join(AUDIT_DIRECTORY);
        check_private_directory(&audit)?;
        let trail = Arc::new(FileAudit::open(&audit)?);
        Self::assemble(settings, system, trail, instance)
    }

    fn assemble(
        settings: Settings,
        system: System,
        trail: Arc<dyn AuditTrail>,
        instance: File,
    ) -> Result<Self, StartError> {
        let node_key = Arc::new(FileNodeKey::load(&settings.state.join(NODE_KEY_FILE))?);
        let config = Arc::new(LiveConfig::new(system.config.read()?));
        let metrics = Arc::new(Metrics::new());
        let parts = Parts {
            node: node_key.public_key().clone(),
            recorder: Recorder::new(trail, system.clock.clone(), metrics.clone()),
            clock: system.clock,
            entropy: system.entropy,
            attestation: system.attestation,
            config: config.clone(),
            metrics: metrics.clone(),
        };
        let access = Arc::new(Access::load(parts, &settings.state)?);
        access.enforce();
        Ok(Self {
            access,
            settings,
            source: system.config,
            config,
            metrics,
            node_key,
            _instance: instance,
        })
    }

    #[must_use]
    pub fn node_key(&self) -> Arc<FileNodeKey> {
        self.node_key.clone()
    }

    #[must_use]
    pub fn local_apps(&self) -> LocalAppDialer {
        LocalAppDialer(self.config.clone())
    }

    pub(crate) fn metrics(&self) -> Arc<Metrics> {
        self.metrics.clone()
    }

    pub(crate) fn relay(&self) -> RelayConfig {
        self.config.current().relay
    }

    pub(crate) fn state_directory(&self) -> &Path {
        &self.settings.state
    }

    pub async fn run<T, A, D>(
        self,
        tunnel: T,
        acceptor: A,
        dialer: D,
        ready: impl FnOnce(),
        stop: impl Future<Output = ()>,
    ) -> Result<(), StartError>
    where
        T: Tunnel,
        A: ChannelAcceptor<T::Stream>,
        D: AppDialer,
    {
        let tasks = Supervisor::new();
        let stopping = tasks.token();
        let tunnel = Arc::new(tunnel);
        let links = Arc::<AdapterLinks>::default();

        let listener = ControlServer::bind(&self.settings.control_socket)?;
        let control = ControlServer {
            access: self.access.clone(),
            config: self.config.clone(),
            administrator: self.settings.administrator,
        };
        tasks.spawn(
            "control",
            finish(
                stopping
                    .clone()
                    .run_until_cancelled_owned(control.run(listener)),
            ),
        );
        if let Some(address) = self.settings.metrics_listen {
            let listener = TcpListener::bind(address).await?;
            let router = probe::router(self.access.clone(), self.metrics.clone());
            let stopping = stopping.clone();
            tasks.spawn("metrics", async move {
                if let Err(error) = home_http::serve(listener, router, stopping).await {
                    tracing::error!(%error, "the metrics listener failed");
                }
            });
        }
        tasks.spawn(
            "enforcement",
            finish(
                stopping
                    .clone()
                    .run_until_cancelled_owned(enforce(self.access.clone())),
            ),
        );
        let mut adapters = AdapterServers::new(
            self.settings.adapters,
            self.access.node_id().clone(),
            TunnelSignals(tunnel.clone()),
            links.clone(),
            self.access.task_grants(),
            self.metrics.clone(),
        );
        if !adapters.reconcile(&self.config.current()) {
            return Err(StartError::AdapterSocket);
        }
        let watch = watch_config(
            self.access.clone(),
            self.config.clone(),
            self.source.clone(),
            adapters,
        );
        tasks.spawn(
            "configuration",
            finish(stopping.clone().run_until_cancelled_owned(watch)),
        );
        let sessions = Arc::new(Sessions::new(
            self.access.clone(),
            Arc::new(dialer),
            links,
            self.metrics.clone(),
        ));
        let accept = accept(tasks.clone(), sessions, tunnel, acceptor);
        tasks.spawn("tunnel", finish(stopping.run_until_cancelled_owned(accept)));
        ready();
        stop.await;
        let unfinished = tasks.shutdown(SHUTDOWN).await;
        if !unfinished.is_empty() {
            tracing::warn!(?unfinished, "some tasks did not stop in time");
        }
        Ok(())
    }
}

async fn finish(work: impl Future<Output = Option<()>>) {
    let _ = work.await;
}

fn claim_instance(state: &Path) -> Result<File, StartError> {
    let file = open_append(&state.join(INSTANCE_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(StartError::Running),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

async fn enforce(access: Arc<Access>) {
    let mut ticks = interval(ENFORCE_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let access = access.clone();
        if tokio::task::spawn_blocking(move || access.enforce())
            .await
            .is_err()
        {
            tracing::error!("an enforcement pass failed");
        }
    }
}

async fn watch_config<K: SignalSink>(
    access: Arc<Access>,
    config: Arc<LiveConfig>,
    source: Arc<dyn ConfigSource>,
    mut adapters: AdapterServers<K>,
) {
    let mut ticks = interval(CONFIG_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let (access, source) = (access.clone(), source.clone());
        let applied = tokio::task::spawn_blocking(move || access.apply_config(source.read()));
        if applied.await.is_err() {
            tracing::error!("a configuration pass failed");
        }
        adapters.reconcile(&config.current());
    }
}

async fn accept<T, A, D>(tasks: Supervisor, sessions: Arc<Sessions<D>>, tunnel: Arc<T>, acceptor: A)
where
    T: Tunnel,
    A: ChannelAcceptor<T::Stream>,
    D: AppDialer,
{
    let acceptor = Arc::new(acceptor);
    let mut last_error: Option<TransportError> = None;
    loop {
        match tunnel.accept().await {
            Ok(stream) => {
                last_error = None;
                let (sessions, acceptor) = (sessions.clone(), acceptor.clone());
                let session = async move { sessions.serve(&*acceptor, stream).await };
                tasks.spawn(
                    "session",
                    finish(tasks.token().run_until_cancelled_owned(session)),
                );
            }
            Err(error) => {
                if last_error.replace(error) != Some(error) {
                    tracing::warn!(%error, "the tunnel is not usable");
                }
                sleep(TUNNEL_PAUSE).await;
            }
        }
    }
}
