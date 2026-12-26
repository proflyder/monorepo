mod enrol;
mod serve;
mod show;

use std::io::Read as _;
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use hub_guard::audit::verify_directory;
use hub_guard::config::{ConfigFile, ConfigSource as _};
use hub_guard::control::{Command, ControlClient, Reply, RoleName};
use hub_guard::platform::Administrator;
use hub_guard::relay::store_join_token;
use hub_guard::service::{AUDIT_DIRECTORY, initialise};
use hub_identity::entropy::SystemEntropy;
use hub_identity::signer::Signer as _;
use hub_protocol::key::NodeId;
use zeroize::Zeroizing;

const STATE_DIRECTORY: &str = "/var/lib/node-guard";
const MAX_TOKEN_BYTES: u64 = 256;
const CONTROL_SOCKET: &str = "/run/node-guard/control.sock";

#[derive(Parser)]
#[command(
    name = "hub-guard",
    about = "Administers the guard of this node",
    version
)]
pub struct Arguments {
    #[command(subcommand)]
    action: Action,
}

#[derive(Args)]
struct State {
    #[arg(long, env = "HUB_GUARD_STATE_DIR", default_value = STATE_DIRECTORY)]
    state_dir: PathBuf,
}

#[derive(Args)]
struct Control {
    #[arg(long, env = "HUB_GUARD_CONTROL_SOCKET", default_value = CONTROL_SOCKET)]
    control_socket: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum RoleArgument {
    Owner,
    Viewer,
    Assistant,
}

impl From<RoleArgument> for RoleName {
    fn from(role: RoleArgument) -> Self {
        match role {
            RoleArgument::Owner => Self::Owner,
            RoleArgument::Viewer => Self::Viewer,
            RoleArgument::Assistant => Self::Assistant,
        }
    }
}

#[derive(Subcommand)]
enum Action {
    #[command(about = "Create the node key; run once as the guard account")]
    Init(State),
    #[command(about = "Store the join token of the relay; reads it from standard input")]
    Join(State),
    #[command(about = "Run the guard")]
    Serve(serve::Options),
    #[command(about = "Check a configuration file and its owner")]
    CheckConfig {
        path: PathBuf,
        #[command(flatten)]
        administrator: Administrator,
    },
    #[command(about = "Check the hash chain of the audit log")]
    VerifyLog(State),
    #[command(about = "Show the node and its state")]
    Status(Control),
    #[command(about = "List enrolled clients")]
    Clients(Control),
    #[command(about = "List open grants")]
    Grants(Control),
    #[command(about = "Enrol a client; needs a confirmation here")]
    Enrol {
        #[command(flatten)]
        control: Control,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum)]
        role: RoleArgument,
        #[arg(long = "app", required = true)]
        apps: Vec<String>,
        #[arg(long, help = "Accept a device that cannot attest its keys")]
        allow_unattested: bool,
    },
    #[command(about = "Replace the lost approval key of a client")]
    ReplaceApprovalKey {
        #[command(flatten)]
        control: Control,
        client: String,
        #[arg(long, help = "Accept a device that cannot attest its keys")]
        allow_unattested: bool,
    },
    #[command(about = "Close one grant")]
    CloseGrant {
        #[command(flatten)]
        control: Control,
        client: String,
        app: String,
    },
    #[command(about = "Remove a client and close its connections")]
    Revoke {
        #[command(flatten)]
        control: Control,
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        client: Option<String>,
        #[arg(long)]
        all: bool,
    },
    #[command(about = "Close every grant and refuse new ones")]
    Lock(Control),
    #[command(about = "Allow grants again")]
    Unlock(Control),
}

pub async fn run(arguments: Arguments) -> anyhow::Result<()> {
    match arguments.action {
        Action::Init(state) => init(&state),
        Action::Join(state) => join(&state),
        Action::Serve(options) => serve::run(options).await,
        Action::CheckConfig {
            path,
            administrator,
        } => check_config(path, administrator),
        Action::VerifyLog(state) => verify_log(&state),
        Action::Status(control) => call(&control, Command::Status).await,
        Action::Clients(control) => call(&control, Command::Clients).await,
        Action::Grants(control) => call(&control, Command::Grants).await,
        Action::Enrol {
            control,
            name,
            role,
            apps,
            allow_unattested,
        } => {
            let command = Command::Enrol {
                name,
                role: role.into(),
                apps,
                require_attestation: !allow_unattested,
            };
            enrol::run(connect(&control).await?, command).await
        }
        Action::ReplaceApprovalKey {
            control,
            client,
            allow_unattested,
        } => {
            let command = Command::ReplaceApprovalKey {
                client,
                require_attestation: !allow_unattested,
            };
            enrol::run(connect(&control).await?, command).await
        }
        Action::CloseGrant {
            control,
            client,
            app,
        } => call(&control, Command::CloseGrant { client, app }).await,
        Action::Revoke {
            control, client, ..
        } => {
            let command = client.map_or(Command::RevokeAll, |client| Command::Revoke { client });
            call(&control, command).await
        }
        Action::Lock(control) => call(&control, Command::Lock).await,
        Action::Unlock(control) => call(&control, Command::Unlock).await,
    }
}

async fn connect(control: &Control) -> anyhow::Result<ControlClient> {
    ControlClient::connect(&control.control_socket)
        .await
        .with_context(|| format!("cannot open {}", control.control_socket.display()))
}

async fn call(control: &Control, command: Command) -> anyhow::Result<()> {
    let reply: Reply = connect(control).await?.call(&command).await?;
    show::reply(&reply);
    Ok(())
}

fn init(state: &State) -> anyhow::Result<()> {
    let key = initialise(&state.state_dir, &SystemEntropy)?;
    println!("node {}", NodeId::from(key.public_key().digest()));
    Ok(())
}

fn join(state: &State) -> anyhow::Result<()> {
    let text = Zeroizing::new(std::io::read_to_string(
        std::io::stdin().take(MAX_TOKEN_BYTES),
    )?);
    store_join_token(&state.state_dir, &text)?;
    println!("stored; it is used at the next start of the guard");
    Ok(())
}

fn check_config(path: PathBuf, administrator: Administrator) -> anyhow::Result<()> {
    let config = ConfigFile {
        path,
        owner: administrator.trusted()?,
    }
    .read()?;
    println!(
        "valid: {} with {} applications",
        config.node_name,
        config.apps.len()
    );
    Ok(())
}

fn verify_log(state: &State) -> anyhow::Result<()> {
    let Some(head) = verify_directory(&state.state_dir.join(AUDIT_DIRECTORY))? else {
        bail!("the audit log is empty");
    };
    println!("intact up to record {}", head.sequence);
    println!("last hash {}", hex::encode(head.hash));
    Ok(())
}
