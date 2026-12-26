use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use clap::Args;
use home_runtime::shutdown_signal;
use home_telemetry::TelemetryBuilder;
use hub_guard::config::ConfigFile;
use hub_guard::platform::{Administrator, SystemClock, notify_ready};
use hub_guard::service::{Guard, Settings, System};
use hub_identity::attestation::{HardwareAttestation, RevocationFile};
use hub_identity::entropy::SystemEntropy;

use super::{Control, State};

const ADAPTERS_DIRECTORY: &str = "/run/hub-guard/adapters";
const REVOCATIONS: &str = "/var/lib/hub-guard-attestation/revocations.json";

#[derive(Args)]
pub struct Options {
    #[arg(
        long,
        env = "HUB_GUARD_CONFIG",
        help = "Configuration file; the administrator owns it"
    )]
    config: PathBuf,
    #[command(flatten)]
    administrator: Administrator,
    #[command(flatten)]
    state: State,
    #[command(flatten)]
    control: Control,
    #[arg(long, env = "HUB_GUARD_ADAPTERS_DIR", default_value = ADAPTERS_DIRECTORY)]
    adapters_dir: PathBuf,
    #[arg(
        long,
        env = "HUB_GUARD_REVOCATIONS",
        default_value = REVOCATIONS,
        help = "Revocation list of Android attestation keys; the administrator owns it"
    )]
    revocations: PathBuf,
    #[arg(
        long,
        env = "HUB_GUARD_METRICS_LISTEN",
        help = "Loopback address for /healthz, /readyz and /metrics; none without it"
    )]
    metrics_listen: Option<SocketAddr>,
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    TelemetryBuilder::new()
        .with_json()
        .init()
        .context("telemetry")?;
    let clock = Arc::new(SystemClock);
    let guard = Guard::open(
        Settings {
            state: options.state.state_dir,
            control_socket: options.control.control_socket,
            adapters: options.adapters_dir,
            administrator: options.administrator.user()?,
            metrics_listen: options.metrics_listen,
        },
        System {
            clock: clock.clone(),
            entropy: Arc::new(SystemEntropy),
            attestation: Arc::new(HardwareAttestation::pinned(Arc::new(RevocationFile {
                path: options.revocations,
                owner: options.administrator.trusted()?,
            }))),
            config: Arc::new(ConfigFile {
                path: options.config,
                owner: options.administrator.trusted()?,
            }),
        },
    )?;
    let ready = || {
        if let Err(error) = notify_ready() {
            tracing::error!(%error, "cannot tell the service manager that the guard is ready");
        }
    };
    guard.serve(clock, ready, shutdown_signal()).await?;
    Ok(())
}
