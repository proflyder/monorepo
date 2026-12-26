use std::collections::BTreeMap;
use std::fs::File;
use std::net::SocketAddrV4;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use anyhow::{Context, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};
use mac_node::accounts::planned;
use mac_node::activation::activate;
use mac_node::check::{Check, probe_pairing};
use mac_node::config::{MacConfig, Owner, T3_PORT};
use mac_node::discovery::{find, folders, version};
use mac_node::health::ServiceHealth;
use mac_node::host::{Mac, clean};
use mac_node::layout::{
    APP, BACKUPS, CONFIG, CONTROL_SOCKET, CURRENT, GUARD_PROGRAM, LOCK, PAIRING_SOCKET, PRODUCT,
    REVOCATION_PLACES, STATE_DIRECTORY, T3_DATA, T3_POLICY,
};
use mac_node::lifecycle::{Lifecycle, UpdateOptions};
use mac_node::plan::describe;
use mac_node::removal::{RemovalOptions, leftovers, uninstall};
use mac_node::service::{become_service, private_directory};
use mac_node::services::{Service, Services};
use mac_node::state::State;
use mac_node::trust::Trust;
use node_release::agent::Agent;
use node_release::bundle::pack::Order;
use node_release::bundle::stage::{Source, listed, verify};
use node_release::connection::AndroidApp;
use node_release::database::Databases;
use node_release::finding::failed;
use node_release::provenance::{RELEASE, SignedRelease};
use node_release::revocations;
use node_release::root::Root;
use node_release::system::System;
use node_release::version::{Version, linked};
use rustix::fs::Mode;

const JOIN_PAUSE: Duration = Duration::from_millis(500);
const NEW_FILES_WITHOUT: Mode = Mode::WGRP.union(Mode::WOTH);

#[derive(Parser)]
#[command(about = "Make this Mac a node of the agent hub", version)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Release {
    #[arg(long)]
    bundle: PathBuf,
    #[arg(long)]
    attestation: PathBuf,
}

impl Release {
    fn source(&self) -> Source<'_> {
        Source {
            product: &PRODUCT,
            bundle: &self.bundle,
            attestation: &self.attestation,
        }
    }
}

#[derive(Args)]
struct Installation {
    #[command(flatten)]
    release: Release,
    #[arg(long, help = "Directory with the files that `downloads` lists")]
    downloads: PathBuf,
}

#[derive(Args)]
struct Draft {
    #[arg(long, help = "Short lower-case name of this Mac in the hub")]
    node: String,
    #[arg(long)]
    relay_address: SocketAddrV4,
    #[arg(long, help = "Output of `hub-relay key show`")]
    relay_key: String,
    #[arg(long, help = "Host and port of the relay for phones")]
    client_relay_address: String,
    #[arg(long, requires = "android_certificate")]
    android_package: Option<String>,
    #[arg(
        long,
        requires = "android_package",
        help = "SHA-256 in hexadecimal digits"
    )]
    android_certificate: Option<String>,
    #[arg(long, help = "Program to use instead of the one that is found")]
    claude: Option<PathBuf>,
    #[arg(long, help = "Program to use instead of the one that is found")]
    codex: Option<PathBuf>,
    #[arg(long, default_value_t = T3_PORT)]
    t3_port: u16,
}

#[derive(Clone, Copy, ValueEnum)]
enum DatabaseAction {
    Backup,
    Restore,
    Prune,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Build a bundle from local programs and the list of pinned components")]
    Pack(Order),
    #[command(about = "Find the agents and print a node.json; run as the owner, not as root")]
    Draft(Draft),
    #[command(about = "Print everything an install creates; changes nothing")]
    Plan {
        #[arg(long)]
        config: PathBuf,
    },
    #[command(about = "List the files an install needs beside the bundle: name and URL")]
    Downloads {
        #[arg(long)]
        bundle: PathBuf,
    },
    #[command(about = "Check name, digest and signed provenance of a bundle")]
    Verify(Release),
    #[command(about = "Install the first version, or finish an install that stopped half-way")]
    Install {
        #[arg(long)]
        config: PathBuf,
        #[command(flatten)]
        installation: Installation,
    },
    #[command(about = "Replace the version; the old one comes back when a check fails")]
    Update {
        #[command(flatten)]
        installation: Installation,
        #[arg(long, help = "Stop running agents")]
        force: bool,
        #[arg(long)]
        allow_downgrade: bool,
        #[arg(
            long,
            help = "Fail on purpose after the health check to test the return"
        )]
        drill: bool,
    },
    #[command(about = "Return to the previous version and its database copy")]
    Rollback {
        #[arg(
            long,
            required = true,
            help = "Conversations since the update are lost"
        )]
        discard_newer_history: bool,
        #[arg(long, help = "Stop running agents")]
        force: bool,
    },
    #[command(about = "Apply a changed node.json and restart the services")]
    Apply,
    #[command(about = "Join the relay; reads the one-time token from standard input")]
    Join,
    #[command(about = "Fail unless the relay has accepted this node")]
    Joined,
    #[command(about = "Enrol a phone: shows a QR code and asks for a confirmation")]
    Enrol {
        #[arg(long)]
        name: String,
    },
    #[command(about = "Close every grant and refuse new ones")]
    Lock,
    #[command(about = "Allow grants again")]
    Unlock,
    #[command(about = "Fetch the list of revoked phone keys")]
    Revocations,
    #[command(about = "Show version, services and the guard")]
    Status,
    #[command(about = "Run the acceptance checks; fails when any check fails")]
    SelfCheck,
    #[command(about = "Remove the node")]
    Uninstall {
        #[arg(long, required = true)]
        yes: bool,
        #[arg(long, help = "Leave the conversations and working copies of T3")]
        keep_history: bool,
        #[arg(long, help = "Delete the working copies T3 made for conversations")]
        discard_worktrees: bool,
        #[arg(long, help = "Stop running agents")]
        force: bool,
    },
    #[command(about = "List what an uninstall left behind; fails when there is anything")]
    Leftovers {
        #[arg(long, help = "User number of the owner; the caller without it")]
        owner: Option<u32>,
    },
    #[command(hide = true)]
    Activate,
    #[command(hide = true)]
    Service { service: Service },
    #[command(hide = true)]
    ProbePairing,
    #[command(hide = true)]
    Database {
        action: DatabaseAction,
        #[arg(long)]
        version: Version,
    },
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

fn trust(root: &Root) -> Trust<'_> {
    Trust {
        root,
        system: &Mac,
        administrator: 0,
    }
}

fn open_lock(root: &Root) -> anyhow::Result<File> {
    ensure!(is_root(), "run this with sudo");
    trust(root).require_existing(STATE_DIRECTORY)?;
    std::fs::create_dir_all(root.path(STATE_DIRECTORY))?;
    File::create(root.path(LOCK)).context("cannot create the lock")
}

fn change(
    action: impl FnOnce(&Lifecycle<'_>, &SignedRelease) -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    let root = Root::system();
    let lock = open_lock(&root)?;
    lock.try_lock().context("another mac-node is running")?;
    let lifecycle = Lifecycle {
        root: &root,
        host: &Mac,
        trust: trust(&root),
        health: &ServiceHealth(&Mac),
        join_pause: JOIN_PAUSE,
    };
    let message = action(&lifecycle, &SignedRelease::new(&RELEASE)?)?;
    println!("{message}");
    Ok(true)
}

fn draft(options: Draft) -> anyhow::Result<bool> {
    ensure!(
        !is_root(),
        "run this as the owner: it starts the agents to ask for their version"
    );
    let home = std::env::home_dir().context("the home folder is not known")?;
    let name = Mac.run("/usr/bin/id", &["-un"])?.trim().to_owned();
    let given: BTreeMap<Agent, PathBuf> = [
        (Agent::Claude, options.claude),
        (Agent::Codex, options.codex),
    ]
    .into_iter()
    .filter_map(|(agent, program)| Some((agent, program?)))
    .collect();
    let caller = std::env::var("PATH").ok();
    let found = find(&folders(&home, caller.as_deref()), given)?;
    for (agent, program) in &found.agents {
        let version = version(program, &home, &found.path)
            .unwrap_or_else(|error| format!("does not start: {error}"));
        eprintln!("{agent}: {} ({version})", program.display());
    }
    for agent in Agent::ALL {
        if !found.agents.contains_key(&agent) {
            eprintln!("{agent}: not found, T3 will not offer it");
        }
    }
    let config = MacConfig {
        node: options.node,
        owner: Owner {
            name,
            uid: rustix::process::getuid().as_raw(),
            gid: rustix::process::getgid().as_raw(),
            home,
        },
        agents: found.agents,
        path: found.path,
        t3_port: options.t3_port,
        relay_address: options.relay_address,
        relay_key: options.relay_key,
        client_relay_address: options.client_relay_address,
        android_app: options
            .android_package
            .zip(options.android_certificate)
            .map(|(package, signing_certificate_sha256)| AndroidApp {
                package,
                signing_certificate_sha256,
            }),
    };
    config.check()?;
    print!("{}", config.text()?);
    Ok(true)
}

fn plan(path: &Path) -> anyhow::Result<bool> {
    let config = MacConfig::load(path)?;
    let policy = Root::system().path(T3_POLICY).exists();
    print!("{}", describe(&config, planned(&Mac)?, policy)?);
    Ok(true)
}

fn guard(arguments: &[&str]) -> anyhow::Result<bool> {
    ensure!(is_root(), "run this with sudo");
    trust(&Root::system()).require(GUARD_PROGRAM)?;
    let (action, rest) = arguments.split_first().context("no command")?;
    let arguments = [&[*action, "--control-socket", CONTROL_SOCKET], rest].concat();
    Err(clean(GUARD_PROGRAM, &arguments).exec()).context("cannot start the guard program")
}

fn fetch_revocations() -> anyhow::Result<usize> {
    let root = Root::system();
    let lock = open_lock(&root)?;
    lock.lock()?;
    revocations::fetch(&root, REVOCATION_PLACES, &Mac, SystemTime::now())
}

fn enrol(name: &str) -> anyhow::Result<bool> {
    if let Err(error) = fetch_revocations() {
        eprintln!("mac-node: {error:#}");
    }
    guard(&["enrol", "--name", name, "--role", "owner", "--app", APP])
}

fn status() -> anyhow::Result<bool> {
    ensure!(is_root(), "run this with sudo");
    let root = Root::system();
    let config = MacConfig::load(&root.path(CONFIG))?;
    let state = State::load(&root)?;
    let current = linked(&root.path(CURRENT))?.context("nothing is installed")?;
    println!("version   {current}");
    if let Some(previous) = state.previous {
        println!("previous  {previous}");
    }
    println!("joined    {}", state.joined);
    println!("t3        {}", config.origin());
    for (agent, program) in &config.agents {
        println!("agent     {agent} {}", program.display());
    }
    let services = Services {
        system: &Mac,
        owner: &config.owner,
    };
    for service in Service::ALL {
        let state = match services.describe(service) {
            None => "not loaded".to_owned(),
            Some(running) => running.process.map_or_else(
                || "waits".to_owned(),
                |process| format!("process {process}"),
            ),
        };
        println!("service   {} {state}", service.name());
    }
    guard(&["status"])
}

fn self_check() -> anyhow::Result<bool> {
    let root = Root::system();
    let lock = open_lock(&root)?;
    lock.lock()?;
    let findings = Check {
        root: &root,
        host: &Mac,
        trust: trust(&root),
        config: &MacConfig::load(&root.path(CONFIG))?,
        now: SystemTime::now(),
    }
    .run();
    for finding in &findings {
        println!("{finding}");
    }
    Ok(!failed(&findings))
}

fn list_leftovers(owner: Option<u32>) -> anyhow::Result<bool> {
    let owner = Owner {
        name: String::new(),
        uid: owner.unwrap_or_else(|| rustix::process::getuid().as_raw()),
        gid: 0,
        home: PathBuf::new(),
    };
    let services = Services {
        system: &Mac,
        owner: &owner,
    };
    let found = leftovers(&Root::system(), &Mac, &services)?;
    for item in &found {
        println!("{item}");
    }
    Ok(found.is_empty())
}

fn database(action: DatabaseAction, version: Version) -> anyhow::Result<bool> {
    ensure!(!is_root(), "only the owner may touch the databases of T3");
    let root = Root::system();
    let (live, backups) = (root.path(T3_DATA), root.path(BACKUPS));
    private_directory(&backups)?;
    let databases = Databases::new(&live, &backups, version);
    match action {
        DatabaseAction::Backup => databases.back_up()?,
        DatabaseAction::Restore => databases.restore()?,
        DatabaseAction::Prune => Databases::keep_only(&backups, version)?,
    }
    Ok(true)
}

fn run(command: Command) -> anyhow::Result<bool> {
    match command {
        Command::Pack(order) => {
            println!("{}", order.fill(&PRODUCT)?.display());
            Ok(true)
        }
        Command::Draft(options) => draft(options),
        Command::Plan { config } => plan(&config),
        Command::Downloads { bundle } => {
            for component in listed(&bundle)? {
                println!("{} {}", component.name, component.url);
            }
            Ok(true)
        }
        Command::Verify(release) => {
            let version = verify(&release.source(), &SignedRelease::new(&RELEASE)?)?;
            println!("version {version} is a release");
            Ok(true)
        }
        Command::Install {
            config,
            installation,
        } => change(|node, trust| {
            let config = MacConfig::load(&config)?;
            let (version, created) = node.install(
                &config,
                &installation.release.source(),
                &installation.downloads,
                trust,
            )?;
            Ok(format!("{created}installed {version}"))
        }),
        Command::Update {
            installation,
            force,
            allow_downgrade,
            drill,
        } => change(|node, trust| {
            let options = UpdateOptions {
                force,
                allow_downgrade,
                drill,
            };
            let version = node.update(
                &installation.release.source(),
                &installation.downloads,
                trust,
                options,
            )?;
            Ok(format!("updated to {version}"))
        }),
        Command::Rollback { force, .. } => {
            change(|node, _| Ok(format!("returned to {}", node.rollback(force)?)))
        }
        Command::Apply => change(|node, _| node.apply().map(|created| format!("{created}applied"))),
        Command::Join => change(|node, _| {
            node.join()?;
            Ok("the relay accepted this node".to_owned())
        }),
        Command::Joined => {
            ensure!(is_root(), "run this with sudo");
            Ok(State::load(&Root::system())?.joined)
        }
        Command::Enrol { name } => enrol(&name),
        Command::Lock => guard(&["lock"]),
        Command::Unlock => guard(&["unlock"]),
        Command::Revocations => {
            let count = fetch_revocations()?;
            println!("{count} revoked keys are listed; the list serves for a day");
            Ok(true)
        }
        Command::Status => status(),
        Command::SelfCheck => self_check(),
        Command::Uninstall {
            keep_history,
            discard_worktrees,
            force,
            ..
        } => change(|node, _| {
            let options = RemovalOptions {
                keep_history,
                discard_worktrees,
                force,
            };
            uninstall(node, options)?;
            Ok("removed; now take the node off the relay and off the phone".to_owned())
        }),
        Command::Leftovers { owner } => list_leftovers(owner),
        Command::Activate => {
            ensure!(is_root(), "run this with sudo");
            let root = Root::system();
            print!("{}", activate(&root, &Mac, trust(&root))?);
            Ok(true)
        }
        Command::Service {
            service: Service::Revocations,
        } => {
            fetch_revocations()?;
            Ok(true)
        }
        Command::Service { service } => become_service(service).map(|()| true),
        Command::ProbePairing => {
            probe_pairing(&Root::system().path(PAIRING_SOCKET), 0).map(|()| true)
        }
        Command::Database { action, version } => database(action, version),
    }
}

fn main() -> ExitCode {
    rustix::process::umask(NEW_FILES_WITHOUT);
    match run(Arguments::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("mac-node: {error:#}");
            ExitCode::FAILURE
        }
    }
}
