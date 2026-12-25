use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use home_telemetry::TelemetryBuilder;
use node_egress::activation::single_socket;
use node_gitcred::app_key::AppKey;
use node_gitcred::broker::Broker;
use node_gitcred::config::Config;
use node_gitcred::credential::MAX_REQUEST;
use node_gitcred::github::{API, GitHub};
use node_gitcred::server::serve;
use tokio::net::UnixListener;

const HELPER_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ANSWER: u64 = 8 * 1024;

#[derive(Parser)]
#[command(about = "Short-lived GitHub App tokens for the apps of this node")]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Answer requests on a socket from systemd")]
    Serve {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    #[command(about = "Git credential helper: pass a request to the service")]
    Helper {
        #[arg(long)]
        socket: PathBuf,
        operation: String,
    },
}

async fn run(config: &Path, key: &Path) -> anyhow::Result<()> {
    let config = Config::load(config)?;
    let pem = std::fs::read(key).context("cannot read the app key")?;
    let key = AppKey::from_pem(config.app_id, &pem)?;
    let github = GitHub::new(
        home_tls::public_https_client()?,
        API,
        config.installation_id,
        key,
    )?;
    let socket = std::os::unix::net::UnixListener::from(single_socket()?);
    socket.set_nonblocking(true)?;
    let listener = UnixListener::from_std(socket)?;
    let broker = Arc::new(Broker::new(config, github));
    tokio::select! {
        () = serve(broker, listener) => anyhow::bail!("the listener ended"),
        () = home_runtime::shutdown_signal() => Ok(()),
    }
}

fn help(socket: &Path, operation: &str) -> anyhow::Result<()> {
    if operation != "get" {
        return Ok(());
    }
    let mut request = Vec::new();
    std::io::stdin()
        .take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut request)?;
    let mut stream = UnixStream::connect(socket).context("the token service is not running")?;
    stream.set_read_timeout(Some(HELPER_TIMEOUT))?;
    stream.write_all(&request)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = Vec::new();
    stream.take(MAX_ANSWER).read_to_end(&mut answer)?;
    std::io::stdout().write_all(&answer)?;
    Ok(())
}

fn main() -> ExitCode {
    let result = match Arguments::parse().command {
        Command::Helper { socket, operation } => help(&socket, &operation),
        Command::Serve { config, key } => TelemetryBuilder::new()
            .with_json()
            .init()
            .context("cannot start logging")
            .and_then(|()| Ok(tokio::runtime::Runtime::new()?))
            .and_then(|runtime| runtime.block_on(run(&config, &key))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("node-gitcred: {error:#}");
            ExitCode::FAILURE
        }
    }
}
