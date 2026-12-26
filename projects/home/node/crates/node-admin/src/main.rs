use std::fs::File;
use std::io::IsTerminal;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::SystemTime;

use anyhow::{Context, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};
use node_admin::acceptance::Acceptance;
use node_admin::activation::activate;
use node_admin::agents::ProcessAgents;
use node_admin::config::NodeConfig;
use node_admin::confinement;
use node_admin::health::ServiceHealth;
use node_admin::instance::Instance;
use node_admin::layout::{CONFIG, CURRENT, LOCK, PRODUCT, REVOCATION_PLACES, STATE_DIRECTORY};
use node_admin::lifecycle::{Lifecycle, UpdateOptions};
use node_admin::probe::{self, Position, Targets};
use node_admin::removal::{leftovers, uninstall};
use node_admin::state::State;
use node_admin::system::Linux;
use node_release::agent::Agent;
use node_release::bundle::components::{self, Platform, chosen};
use node_release::bundle::pack::{Inputs, pack};
use node_release::bundle::stage::{Source, listed, verify};
use node_release::database::Databases;
use node_release::finding::failed;
use node_release::provenance::{RELEASE, SignedRelease};
use node_release::revocations;
use node_release::root::Root;
use node_release::version::{Version, linked};

#[derive(Parser)]
#[command(about = "Install, update and check an agent node", version)]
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

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    Enable,
    Disable,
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
    Pack {
        #[arg(long)]
        version: Version,
        #[arg(long)]
        components: PathBuf,
        #[arg(long, value_enum)]
        platform: Platform,
        #[arg(long)]
        programs: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    #[command(about = "List the files that this node needs from a bundle: name and URL")]
    Downloads {
        #[arg(long)]
        bundle: PathBuf,
    },
    #[command(about = "Check name, digest and signed provenance of a bundle")]
    Verify(Release),
    #[command(about = "Install the first version")]
    Install(Installation),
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
    #[command(about = "Fetch the revocation list that an enrolment with a hardware key needs")]
    Revocations,
    #[command(about = "Switch the assistant instance on or off")]
    Assistant { switch: Switch },
    #[command(about = "Run a command with the rights of an instance")]
    Run {
        #[arg(long)]
        instance: Instance,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    #[command(about = "Show versions and instances")]
    Status,
    #[command(about = "Run the acceptance checks; fails when any check fails")]
    SelfCheck {
        #[arg(long, requires = "attestation")]
        bundle: Option<PathBuf>,
        #[arg(long, requires = "bundle")]
        attestation: Option<PathBuf>,
    },
    #[command(about = "Remove everything but the projects")]
    Uninstall {
        #[arg(long, required = true)]
        yes: bool,
        #[arg(long, help = "Remove the projects too")]
        purge: bool,
        #[arg(long, help = "Stop running agents")]
        force: bool,
    },
    #[command(about = "List what an uninstall left behind; fails when there is anything")]
    Leftovers,
    #[command(hide = true)]
    Activate,
    #[command(hide = true)]
    Probe {
        #[arg(long)]
        position: Position,
        #[arg(long)]
        instance: Instance,
        #[arg(long = "agent")]
        agents: Vec<Agent>,
        #[arg(long)]
        private_host: Option<String>,
        #[arg(long)]
        repository: Option<String>,
    },
    #[command(hide = true)]
    Database {
        action: DatabaseAction,
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        version: Version,
    },
}

fn require_root() -> anyhow::Result<()> {
    ensure!(rustix::process::geteuid().is_root(), "run this as root");
    Ok(())
}

fn lock(root: &Root) -> anyhow::Result<File> {
    use std::os::unix::fs::DirBuilderExt;

    require_root()?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root.path(STATE_DIRECTORY))?;
    let file = File::create(root.path(LOCK)).context("cannot create the lock")?;
    file.try_lock().context("another node-admin is running")?;
    Ok(file)
}

fn change(
    action: impl FnOnce(&Lifecycle<'_>, &SignedRelease) -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    let root = Root::system();
    let _lock = lock(&root)?;
    let system = Linux;
    let health = ServiceHealth {
        root: &root,
        system: &system,
    };
    let agents = ProcessAgents {
        root: &root,
        system: &system,
    };
    let lifecycle = Lifecycle {
        root: &root,
        system: &system,
        agents: &agents,
        health: &health,
    };
    let message = action(&lifecycle, &SignedRelease::new(&RELEASE)?)?;
    println!("{message}");
    Ok(true)
}

fn confined(instance: Instance, command: &[String]) -> anyhow::Result<bool> {
    require_root()?;
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let arguments = confinement::arguments(&Root::system(), instance, interactive, command)?;
    Err(std::process::Command::new("systemd-run")
        .args(arguments)
        .exec())
    .context("cannot start systemd-run")
}

fn status() -> anyhow::Result<bool> {
    require_root()?;
    let root = Root::system();
    let state = State::load(&root)?;
    let current = linked(&root.path(CURRENT))?.context("nothing is installed")?;
    println!("version: {current}");
    if let Some(previous) = state.previous {
        println!("previous: {previous}");
    }
    for instance in state.enabled() {
        println!("enabled: {instance}");
    }
    Ok(true)
}

fn self_check(release: Option<&Release>) -> anyhow::Result<bool> {
    let root = Root::system();
    let _lock = lock(&root)?;
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let findings = Acceptance {
        root: &root,
        system: &Linux,
        provenance: &SignedRelease::new(&RELEASE)?,
        config: &config,
        bundle: release.map(Release::source),
    }
    .run(&State::load(&root)?)?;
    for finding in &findings {
        println!("{finding}");
    }
    Ok(!failed(&findings))
}

fn database(
    action: DatabaseAction,
    directory: &std::path::Path,
    version: Version,
) -> anyhow::Result<bool> {
    let live = directory.join("home/.t3/userdata");
    let backups = directory.join("backups");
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
        Command::Pack {
            version,
            components,
            platform,
            programs,
            output,
        } => {
            let path = pack(
                &Inputs {
                    product: &PRODUCT,
                    version,
                    components: &components::load(&components, platform)?,
                    programs: &programs,
                },
                &output,
            )?;
            println!("{}", path.display());
            Ok(true)
        }
        Command::Downloads { bundle } => {
            let agents = NodeConfig::load(&Root::system().path(CONFIG))?.agents;
            for component in chosen(&listed(&bundle)?, &agents) {
                println!("{} {}", component.name, component.url);
            }
            Ok(true)
        }
        Command::Verify(release) => {
            let version = verify(&release.source(), &SignedRelease::new(&RELEASE)?)?;
            println!("version {version} is a release");
            Ok(true)
        }
        Command::Install(installation) => change(|node, trust| {
            let (version, created) = node.install(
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
            Ok(format!(
                "updated to {}",
                node.update(
                    &installation.release.source(),
                    &installation.downloads,
                    trust,
                    options
                )?
            ))
        }),
        Command::Rollback { force, .. } => {
            change(|node, _| Ok(format!("returned to {}", node.rollback(force)?)))
        }
        Command::Apply => change(|node, _| node.apply().map(|created| format!("{created}applied"))),
        Command::Revocations => {
            let root = Root::system();
            let _lock = lock(&root)?;
            let count = revocations::fetch(&root, REVOCATION_PLACES, &Linux, SystemTime::now())?;
            println!("{count} revoked keys are listed; the list serves for a day");
            Ok(true)
        }
        Command::Assistant { switch } => change(|node, _| {
            node.set_assistant(matches!(switch, Switch::Enable))?;
            Ok("done".to_owned())
        }),
        Command::Run { instance, command } => confined(instance, &command),
        Command::Status => status(),
        Command::SelfCheck {
            bundle,
            attestation,
        } => {
            let release = bundle
                .zip(attestation)
                .map(|(bundle, attestation)| Release {
                    bundle,
                    attestation,
                });
            self_check(release.as_ref())
        }
        Command::Uninstall { purge, force, .. } => change(|node, _| {
            uninstall(node, purge, force)?;
            Ok("removed; now revoke by hand: the Claude token, the Codex session, the GitHub App key and the enrolment of this node".to_owned())
        }),
        Command::Leftovers => {
            require_root()?;
            let found = leftovers(&Root::system(), &Linux)?;
            for item in &found {
                println!("{item}");
            }
            Ok(found.is_empty())
        }
        Command::Activate => {
            require_root()?;
            print!("{}", activate(&Root::system(), &Linux)?);
            Ok(true)
        }
        Command::Probe {
            position,
            instance,
            agents,
            private_host,
            repository,
        } => {
            let targets = Targets {
                agents: &agents,
                private_host: private_host.as_deref(),
                repository: repository.as_deref(),
            };
            println!(
                "{}",
                serde_json::to_string(&probe::run(position, instance, targets))?
            );
            Ok(true)
        }
        Command::Database {
            action,
            directory,
            version,
        } => database(action, &directory, version),
    }
}

fn main() -> ExitCode {
    match run(Arguments::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("node-admin: {error:#}");
            ExitCode::FAILURE
        }
    }
}
