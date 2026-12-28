use std::io::Read as _;
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use anyhow::{Context, ensure};
use clap::{Args, Parser, Subcommand};
use node_release::agent::Agent;
use node_release::bundle::pack::Order;
use node_release::bundle::stage::{Source, listed, verify};
use node_release::connection::AndroidApp;
use node_release::finding::failed;
use node_release::provenance::{RELEASE, SignedRelease};
use node_release::root::Root;
use node_release::version::linked;
use owner_node::assistant::commands::{self, AssistantCommand, invitation};
use owner_node::assistant::switch::Switch;
use owner_node::check::{Check, SESSION_ENDED};
use owner_node::config::{NodeConfig, T3_PORT};
use owner_node::control::Background;
use owner_node::draft::{Draft, Relay};
use owner_node::files::claim;
use owner_node::launch::text;
use owner_node::layout::{
    APP, CONFIG, CONTROL_SOCKET, CURRENT, FOLDER, GUARD_PROGRAM, MACHINE, NAME, PRODUCT, installed,
};
use owner_node::lifecycle::{Lifecycle, UpdateOptions};
use owner_node::pairing::Door;
use owner_node::plan::{describe, has_t3_policy};
use owner_node::process::{Local, clean, hand_over, refuse_administrator, wait};
use owner_node::product::product_for;
use owner_node::record::{Record, lock, lock_claimed, supervisor};
use owner_node::removal::{RemovalOptions, remove};
use owner_node::state::State;
use owner_node::supervisor::supervise;
#[cfg(windows)]
use owner_node::system::setup::{Curl, Setup, Window, has_clients};
#[cfg(unix)]
use owner_node::{
    backup::{self, commands::BackupCommand},
    process::Process,
    system::autostart::{self, AutostartOptions, Kept, LAUNCHCTL, Launchd},
    system::supervision::watch_over,
};
use owner_node::{pairing, revocation};

#[cfg(windows)]
const FIRST_DEVICE: &str = "phone";
const LONGEST_TOKEN: u64 = 4096;
#[cfg(unix)]
const LAUNCHCTL_VARIABLE: &str = "AGENT_HUB_LAUNCHCTL";
const JOIN_PAUSE: Duration = Duration::from_millis(500);

#[derive(Parser)]
#[command(name = NAME, about = format!("Run this {MACHINE} as a node of the agent hub"), version)]
struct Arguments {
    #[arg(long, help = "Folder of the node; ~/AgentHub when not given")]
    folder: Option<PathBuf>,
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
struct DraftOptions {
    #[arg(long, help = format!("Short lower-case name of this {MACHINE} in the hub"))]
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

#[derive(Subcommand)]
enum Command {
    #[command(about = format!("Start the node in the background"))]
    Start,
    #[command(about = "Stop the node with all its agents")]
    Stop,
    #[cfg(unix)]
    #[command(
        subcommand,
        about = "Start the node when you log in to this Mac; off after an installation"
    )]
    Autostart(AutostartCommand),
    #[command(about = "Show version, parts and the guard")]
    Status,
    #[command(about = "Run the acceptance checks; fails when any check fails")]
    SelfCheck,
    #[command(about = "Enrol a phone: shows a QR code and asks for a confirmation")]
    Enrol {
        #[arg(long)]
        name: String,
    },
    #[command(about = format!("Show a code that pairs the T3 app with this {MACHINE}"))]
    Pair,
    #[command(subcommand, about = "Let assistants work in projects of this node")]
    Assistant(AssistantCommand),
    #[cfg(unix)]
    #[command(
        subcommand,
        about = "Keep encrypted copies of chosen T3 threads on a server"
    )]
    Backup(BackupCommand),
    #[command(about = "Close every grant and refuse new ones")]
    Lock,
    #[command(about = "Allow grants again")]
    Unlock,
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
    #[command(about = "Stop the node and delete its folder")]
    Remove {
        #[arg(long, help = "Delete the working copies T3 made for conversations")]
        discard_worktrees: bool,
        #[arg(long, help = "Stop running agents")]
        force: bool,
    },
    #[command(about = "Join the relay; reads the one-time token from standard input")]
    Join,
    #[command(about = "Fail unless the relay has accepted this node")]
    Joined,
    #[command(about = "Find the agents and print a node.json")]
    Draft(DraftOptions),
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
    #[cfg(windows)]
    #[command(
        about = "Download, install or update, join and start; asks before it changes anything"
    )]
    Setup {
        #[arg(long)]
        version: node_release::version::Version,
        #[arg(long, help = "SHA-256 of the bundle")]
        bundle: String,
        #[arg(
            long,
            default_value = "pc",
            help = "Short lower-case name of this PC in the hub"
        )]
        node: String,
    },
    #[command(about = "Build a bundle from local programs and the list of pinned components")]
    Pack(Order),
    #[command(hide = true)]
    Supervise,
    #[cfg(unix)]
    #[command(hide = true)]
    Watch { supervisor: String },
    #[cfg(windows)]
    #[command(hide = true)]
    Interrupt { process: u32 },
    #[command(hide = true)]
    ServePairing,
    #[command(hide = true)]
    ServeTasksPairing,
    #[command(hide = true)]
    KeepRevocations,
    #[cfg(unix)]
    #[command(hide = true)]
    KeepBackup,
}

#[cfg(unix)]
#[derive(Subcommand)]
enum AutostartCommand {
    #[command(about = "Let launchd start and keep the node; restarts a running node")]
    On {
        #[arg(long, help = "Stop running agents")]
        force: bool,
        #[arg(
            long,
            help = "Place the launcher of this version; macOS asks again for access to folders"
        )]
        replace_launcher: bool,
    },
    #[command(about = "Do not start the node at the next login; a running node runs on")]
    Off,
}

#[cfg(unix)]
fn control(root: &Root) -> Kept<'_> {
    let launchctl = std::env::var(LAUNCHCTL_VARIABLE).unwrap_or_else(|_| LAUNCHCTL.to_owned());
    Kept {
        background: Background(root),
        launchd: Launchd::new(root, &Local, launchctl),
    }
}

#[cfg(windows)]
const fn control(root: &Root) -> Background<'_> {
    Background(root)
}

fn change(
    root: &Root,
    action: impl FnOnce(&Lifecycle<'_>) -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    let _lock = lock(root)?;
    change_locked(root, action)
}

fn change_locked(
    root: &Root,
    action: impl FnOnce(&Lifecycle<'_>) -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    let message = action(&Lifecycle {
        root,
        system: &Local,
        control: &control(root),
        join_pause: JOIN_PAUSE,
    })?;
    println!("{message}");
    Ok(true)
}

fn draft(options: DraftOptions) -> anyhow::Result<bool> {
    let config = Draft {
        node: options.node,
        relay: Relay {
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
        },
        home: home()?,
        caller_path: std::env::var("PATH").ok(),
        agents: [
            (Agent::Claude, options.claude),
            (Agent::Codex, options.codex),
        ]
        .into_iter()
        .filter_map(|(agent, program)| Some((agent, program?)))
        .collect(),
        t3_port: options.t3_port,
    }
    .config()?;
    print!("{}", config.text()?);
    Ok(true)
}

fn home() -> anyhow::Result<PathBuf> {
    std::env::home_dir().context("the home folder is not known")
}

fn plan(root: &Root, path: &Path) -> anyhow::Result<bool> {
    let config = NodeConfig::load(path)?;
    print!("{}", describe(root, &config, has_t3_policy())?);
    Ok(true)
}

fn guard(root: &Root, arguments: &[&str]) -> anyhow::Result<bool> {
    ensure!(
        supervisor(root)?.is_some(),
        "the node is stopped: use start"
    );
    let (action, rest) = arguments.split_first().context("no command")?;
    let socket = text(root, CONTROL_SOCKET);
    let arguments = [&[*action, "--control-socket", &socket], rest].concat();
    hand_over(&mut clean(installed(root, GUARD_PROGRAM)?, &arguments))
}

fn enrol(root: &Root, name: &str) -> anyhow::Result<bool> {
    if let Err(error) = revocation::fetch(root) {
        eprintln!("{NAME}: {error:#}");
    }
    guard(
        root,
        &["enrol", "--name", name, "--role", "owner", "--app", APP],
    )
}

fn invite(root: &Root, name: &str) -> anyhow::Result<bool> {
    ensure!(
        Switch::read(root)? == Switch::On,
        "the assistant is off: use `assistant on` first"
    );
    guard(root, &[&["enrol"], &invitation(name)[..]].concat())
}

fn status(root: &Root) -> anyhow::Result<bool> {
    let current = linked(&root.path(CURRENT))?.context("nothing is installed")?;
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let state = State::load(root)?;
    println!("version   {current}");
    if let Some(previous) = state.previous {
        println!("previous  {previous}");
    }
    println!("joined    {}", state.joined);
    #[cfg(unix)]
    println!(
        "autostart {}",
        if control(root).launchd.is_on()? {
            "on"
        } else {
            "off"
        }
    );
    println!("assistant {}", Switch::read(root)?.name());
    #[cfg(unix)]
    for line in backup::summary(root) {
        println!("{line}");
    }
    println!("t3        {}", config.origin());
    for (agent, program) in &config.agents {
        println!("agent     {agent} {}", program.display());
    }
    let Some(process) = supervisor(root)? else {
        println!("running   false");
        return Ok(true);
    };
    println!("running   true, process {process}");
    let record = Record::load(root)?;
    if record.session_ended == Some(true) {
        println!("attention {SESSION_ENDED}");
    }
    for (part, state) in record.parts {
        let process = state.process.map_or_else(
            || "waits for its next start".to_owned(),
            |process| format!("process {}", process.id),
        );
        println!(
            "part      {} {process}, start {}",
            part.name(),
            state.starts
        );
    }
    guard(root, &["status"])
}

fn self_check(root: &Root) -> anyhow::Result<bool> {
    let _lock = lock(root)?;
    #[cfg_attr(windows, expect(unused_mut))]
    let mut findings = Check {
        root,
        system: &Local,
        config: &NodeConfig::load(&root.path(CONFIG))?,
        now: SystemTime::now(),
    }
    .run();
    #[cfg(unix)]
    findings.extend(control(root).launchd.findings()?);
    for finding in &findings {
        println!("{finding}");
    }
    Ok(!failed(&findings))
}

fn install(root: &Root, config: &Path, installation: &Installation) -> anyhow::Result<bool> {
    let config = NodeConfig::load(config)?;
    let provenance = SignedRelease::new(&RELEASE)?;
    let source = installation.release.source();
    verify(&source, &provenance)?;
    claim(root)?;
    let _lock = lock_claimed(root)?;
    change_locked(root, |node| {
        let version = node.install(&config, &source, &installation.downloads, &provenance)?;
        Ok(format!("installed {version}"))
    })
}

fn run(root: &Root, command: Command) -> anyhow::Result<bool> {
    match command {
        Command::Start => change(root, |node| {
            let started = node.start()?;
            Ok(if started { "started" } else { "already runs" }.to_owned())
        }),
        Command::Stop => change(root, |node| {
            node.control.stop()?;
            Ok("stopped".to_owned())
        }),
        #[cfg(unix)]
        Command::Autostart(command) => change(root, |node| {
            let kept = control(root);
            match command {
                AutostartCommand::On {
                    force,
                    replace_launcher,
                } => {
                    let options = AutostartOptions {
                        force,
                        replace_launcher,
                    };
                    autostart::on(node, &kept, options)
                }
                AutostartCommand::Off => autostart::off(&kept),
            }
        }),
        Command::Status => status(root),
        Command::SelfCheck => self_check(root),
        Command::Enrol { name } => enrol(root, &name),
        Command::Pair => pairing::show(root),
        Command::Assistant(AssistantCommand::Invite { name }) => invite(root, &name),
        Command::Assistant(AssistantCommand::Change(command)) => {
            change(root, |node| commands::run(node, command))
        }
        #[cfg(unix)]
        Command::Backup(command) => backup::commands::run(root, command),
        Command::Lock => guard(root, &["lock"]),
        Command::Unlock => guard(root, &["unlock"]),
        Command::Update {
            installation,
            force,
            allow_downgrade,
            drill,
        } => change(root, |node| {
            let options = UpdateOptions {
                force,
                allow_downgrade,
                drill,
            };
            let version = node.update(
                &installation.release.source(),
                &installation.downloads,
                &SignedRelease::new(&RELEASE)?,
                options,
            )?;
            Ok(format!("updated to {version}"))
        }),
        Command::Rollback { force, .. } => change(root, |node| {
            Ok(format!("returned to {}", node.rollback(force)?))
        }),
        Command::Remove {
            discard_worktrees,
            force,
        } => change(root, |node| {
            let options = RemovalOptions {
                discard_worktrees,
                force,
            };
            remove(node, options)?;
            Ok("removed; now take the node off the relay and off the phone".to_owned())
        }),
        Command::Join => change(root, |node| {
            node.join(&std::io::read_to_string(
                std::io::stdin().take(LONGEST_TOKEN),
            )?)?;
            Ok("the relay accepted this node".to_owned())
        }),
        Command::Joined => Ok(State::load(root)?.joined),
        Command::Draft(options) => draft(options),
        Command::Plan { config } => plan(root, &config),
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
        } => install(root, &config, &installation),
        Command::Pack(order) => {
            println!("{}", order.fill(product_for(order.platform())?)?.display());
            Ok(true)
        }
        #[cfg(windows)]
        Command::Setup {
            version,
            bundle,
            node,
        } => {
            let own = std::env::current_exe()?;
            Setup {
                root,
                version,
                sha256: &bundle,
                node: &node,
                home: home()?,
                caller_path: std::env::var("PATH").ok(),
                work: own.parent().context("this program has no folder")?,
                downloads: &Curl,
                dialogue: &Window,
                provenance: &SignedRelease::new(&RELEASE)?,
            }
            .run()?;
            if has_clients(root)? {
                println!("a device is enrolled already; `enrol --name NAME` adds one more");
                return Ok(true);
            }
            enrol(root, FIRST_DEVICE)
        }
        Command::Supervise => wait(supervise(root)).map(|()| true),
        #[cfg(unix)]
        Command::Watch { supervisor } => {
            let supervisor: Process = serde_json::from_str(&supervisor)?;
            wait(watch_over(root, &supervisor)).map(|()| true)
        }
        #[cfg(windows)]
        Command::Interrupt { process } => {
            windows_owner::console::leave_own_and_interrupt(process)?;
            Ok(true)
        }
        Command::ServePairing => wait(pairing::serve(root, Door::Signals)).map(|()| true),
        Command::ServeTasksPairing => wait(pairing::serve(root, Door::Tasks)).map(|()| true),
        Command::KeepRevocations => wait(revocation::keep(root)).map(|()| true),
        #[cfg(unix)]
        Command::KeepBackup => backup::keep(root).map(|()| true),
    }
}

fn start(arguments: Arguments) -> anyhow::Result<bool> {
    refuse_administrator()?;
    let folder = match arguments.folder {
        Some(folder) => std::path::absolute(folder)?,
        None => home()?.join(FOLDER),
    };
    run(&Root::at(&folder), arguments.command)
}

fn main() -> ExitCode {
    #[cfg(unix)]
    rustix::process::umask(rustix::fs::Mode::RWXG | rustix::fs::Mode::RWXO);
    let arguments = Arguments::parse();
    #[cfg(windows)]
    let removes = matches!(arguments.command, Command::Remove { .. });
    match start(arguments) {
        #[cfg(windows)]
        Ok(true) if removes => ExitCode::from(owner_node::system::layout::EXIT_REMOVED),
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{NAME}: {error:#}");
            ExitCode::FAILURE
        }
    }
}
