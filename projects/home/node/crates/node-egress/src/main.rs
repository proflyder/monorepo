use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use home_telemetry::TelemetryBuilder;
use node_egress::activation::single_socket;
use node_egress::hosts::{AllowList, HostPattern};
use node_egress::network::SystemNetwork;
use node_egress::proxy::{Limits, Proxy};
use serde::Deserialize;
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(about = "Allowlisting CONNECT proxy on a socket from systemd")]
struct Arguments {
    #[arg(long)]
    config: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    hosts: Vec<HostPattern>,
}

fn load(path: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&text).with_context(|| format!("invalid {}", path.display()))
}

async fn run(arguments: Arguments) -> anyhow::Result<()> {
    let config = load(&arguments.config)?;
    let socket = std::net::TcpListener::from(single_socket()?);
    socket.set_nonblocking(true)?;
    let listener = TcpListener::from_std(socket)?;
    let proxy = Arc::new(Proxy::new(
        AllowList::new(config.hosts),
        SystemNetwork,
        Limits::default(),
    ));
    tokio::select! {
        () = proxy.serve(listener) => anyhow::bail!("the listener ended"),
        () = home_runtime::shutdown_signal() => Ok(()),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let arguments = Arguments::parse();
    if let Err(error) = TelemetryBuilder::new().with_json().init() {
        eprintln!("node-egress: cannot start logging: {error}");
        return ExitCode::FAILURE;
    }
    match run(arguments).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "stopped");
            ExitCode::FAILURE
        }
    }
}
