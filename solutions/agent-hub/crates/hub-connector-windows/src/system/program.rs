use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use home_telemetry::TelemetryBuilder;
use hub_connector::agent::Agent;
use hub_connector::channels::{Channels, TcpDialers};
use hub_connector::cli::{Command, execute};
use hub_connector::forward::{Forwarder, Observer, Refusal, Route};
use hub_connector::registry::RegistryStore;
use hub_connector::toolkit::Toolkit;
use hub_identity::signer::KeyStore as _;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::consent::MessageConsent;
use super::keys::DeviceKeys;
use super::process::{SystemProcesses, own_sid};
use super::socket::ExclusiveBinder;
use super::tray::Tray;
use crate::controller::Controller;
use crate::notice::{RefusalNotices, Ui as _};
use crate::owner::ProcessOwnerCheck;
use crate::programs::Programs;

const FOLDER: &str = "AgentHub";
const LOG: &str = "connector.log";
const OLD_LOG: &str = "connector.old.log";
const MAX_LOG_BYTES: u64 = 1024 * 1024;
const HOLD: Duration = Duration::from_secs(10);
const WORKERS: usize = 2;
const WAITING_COMMANDS: usize = 8;

type Failure = Box<dyn std::error::Error + Send + Sync>;
type DeviceToolkit = Toolkit<DeviceKeys, MessageConsent, TcpDialers>;

#[derive(Parser)]
#[command(name = "hub-connector", about = "Access to applications on own nodes")]
struct Arguments {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    #[command(flatten)]
    Hub(Command),
    #[command(about = "Allow a program to use the connector")]
    Allow { program: PathBuf },
    #[command(about = "Stop allowing a program")]
    Disallow { program: String },
    #[command(about = "List the allowed programs")]
    Programs,
    #[command(about = "Forward connections without the tray until Ctrl+C")]
    Run,
}

fn directory() -> Result<PathBuf, Failure> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    let directory = Path::new(&base).join(FOLDER);
    std::fs::create_dir_all(&directory)?;
    Ok(directory)
}

fn runtime() -> io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(WORKERS)
        .enable_all()
        .build()
}

fn toolkit(directory: &Path) -> Result<DeviceToolkit, Failure> {
    let keys = DeviceKeys::new(directory);
    let channels = Channels::new(TcpDialers, keys.channel()?, HOLD)?;
    Ok(Toolkit {
        keys,
        consent: MessageConsent,
        channels: Arc::new(channels),
        registry: RegistryStore::open(directory)?,
    })
}

fn agent(
    directory: &Path,
    toolkit: &DeviceToolkit,
    observer: Arc<dyn Observer>,
) -> Result<Agent<TcpDialers>, Failure> {
    let owner = ProcessOwnerCheck {
        lookup: SystemProcesses,
        user_sid: own_sid().ok_or("the own user cannot be determined")?,
        programs: Programs::new(directory),
    };
    let channels = toolkit.channels.clone();
    let binder = Arc::new(ExclusiveBinder);
    let forwarder = Forwarder::new(channels, Arc::new(owner), binder, observer);
    Ok(Agent::new(forwarder))
}

fn finished(result: Result<(), Failure>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "stopped");
            ExitCode::FAILURE
        }
    }
}

#[must_use]
pub fn command() -> ExitCode {
    let arguments = Arguments::parse();
    if let Err(error) = TelemetryBuilder::new().with_stderr().init() {
        eprintln!("no log: {error}");
    }
    finished(run_action(arguments.action))
}

fn run_action(action: Action) -> Result<(), Failure> {
    let directory = directory()?;
    let programs = Programs::new(&directory);
    let mut output = io::stdout();
    match action {
        Action::Hub(command) => {
            let toolkit = toolkit(&directory)?;
            let mut input = io::BufReader::new(io::stdin());
            let action = execute(command, &toolkit, &mut input, &mut output);
            Ok(runtime()?.block_on(action)?)
        }
        Action::Allow { program } => Ok(writeln!(output, "{}", programs.allow(&program)?)?),
        Action::Disallow { program } => {
            let text = match programs.disallow(&program)? {
                true => "removed",
                false => "it was not allowed",
            };
            Ok(writeln!(output, "{text}")?)
        }
        Action::Programs => {
            for program in programs.load()? {
                writeln!(output, "{program}")?;
            }
            Ok(())
        }
        Action::Run => run_agent(&directory),
    }
}

struct Logged;

impl Observer for Logged {
    fn refused(&self, route: &Route, refusal: Refusal) {
        tracing::warn!(node = %route.node, app = %route.app, reason = %refusal, "refused");
    }
}

fn run_agent(directory: &Path) -> Result<(), Failure> {
    let toolkit = toolkit(directory)?;
    let agent = agent(directory, &toolkit, Arc::new(Logged))?;
    let stop = CancellationToken::new();
    runtime()?.block_on(async {
        let interrupted = async {
            let signal = tokio::signal::ctrl_c().await;
            stop.cancel();
            signal
        };
        tokio::pin!(interrupted);
        let following = agent.follow(&toolkit.registry, stop.clone());
        tokio::pin!(following);
        tokio::select! {
            result = &mut following => return Ok(result?),
            signal = &mut interrupted => signal?,
        }
        Ok(following.await?)
    })
}

#[must_use]
pub fn tray() -> ExitCode {
    let Ok(directory) = directory() else {
        return ExitCode::FAILURE;
    };
    if start_log(&directory).is_err() {
        return ExitCode::FAILURE;
    }
    finished(run_tray(&directory))
}

fn start_log(directory: &Path) -> io::Result<()> {
    let log = directory.join(LOG);
    if std::fs::metadata(&log).is_ok_and(|file| file.len() > MAX_LOG_BYTES) {
        std::fs::rename(&log, directory.join(OLD_LOG))?;
    }
    TelemetryBuilder::new().with_file(log).init()
}

fn run_tray(directory: &Path) -> Result<(), Failure> {
    let toolkit = Arc::new(toolkit(directory)?);
    let (sender, commands) = mpsc::channel(WAITING_COMMANDS);
    let on_command = move |command| {
        if let Err(error) = sender.try_send(command) {
            tracing::warn!(%error, "a menu command was dropped");
        }
    };
    let (tray, handle) = Tray::create(Box::new(on_command))?;
    let ui = Arc::new(handle);
    let observer = Arc::new(RefusalNotices::new(ui.clone()));
    let agent = Arc::new(agent(directory, &toolkit, observer)?);
    let runtime = runtime()?;
    let stop = CancellationToken::new();
    let (following, registry, stopped) = (agent.clone(), toolkit.registry.clone(), stop.clone());
    let failed = ui.clone();
    let follower = runtime.spawn(async move {
        let result = following.follow(&registry, stopped).await;
        if let Err(error) = &result {
            tracing::error!(%error, "the connector cannot run");
            failed.quit();
        }
        result
    });
    runtime.spawn(Controller::new(toolkit, agent, ui).run(commands, stop.clone()));
    tray.run();
    stop.cancel();
    let result = runtime.block_on(follower)?;
    runtime.shutdown_background();
    Ok(result?)
}
