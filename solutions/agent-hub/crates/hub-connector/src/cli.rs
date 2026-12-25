use std::io::{BufRead, Read as _, Write};

use clap::Subcommand;
use hub_identity::signer::ApprovalSigner as _;
use hub_protocol::key::{AppId, ClientId};

use crate::approval::{Ask, Consent, role_name};
use crate::channels::RelayDialers;
use crate::duration::{parse_seconds, show_seconds};
use crate::keys::ClientKeys;
use crate::registry::Alias;
use crate::toolkit::{ActionError, Toolkit};

const MAX_INVITE_CHARS: u64 = 4096;

#[derive(Clone, Debug, Subcommand)]
pub enum Command {
    #[command(about = "Enrol at a node with the invite text from standard input")]
    Enrol {
        #[arg(long, value_parser = Alias::parse, help = "Name of the node on this device")]
        alias: Option<Alias>,
    },
    #[command(about = "Show the nodes, their applications and the open access")]
    Status {
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Open an application for a time such as 15m or 4h")]
    Open {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(value_parser = AppId::parse)]
        app: AppId,
        #[arg(value_name = "TIME", value_parser = parse_seconds)]
        seconds: u32,
    },
    #[command(about = "Extend open access: the time counts from now")]
    Renew {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(value_parser = AppId::parse)]
        app: AppId,
        #[arg(value_name = "TIME", value_parser = parse_seconds)]
        seconds: u32,
    },
    #[command(about = "Close the access of this device to an application")]
    Close {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(value_parser = AppId::parse)]
        app: AppId,
    },
    #[command(about = "Close all access to a node until it is unlocked there")]
    Lock {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
    },
    #[command(about = "List the clients enrolled at a node")]
    Clients {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
    },
    #[command(about = "Show who did what on a node, newest first")]
    History {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(
            long,
            default_value_t = 0,
            help = "Start below this number; 0 is the newest"
        )]
        before: u64,
    },
    #[command(about = "Remove another client from a node")]
    Revoke {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(value_parser = ClientId::parse)]
        client: ClientId,
    },
    #[command(
        about = "Forget a node on this device; the node keeps the client until it is revoked"
    )]
    Forget {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
    },
    #[command(about = "Choose the local port of an application")]
    Port {
        #[arg(value_parser = Alias::parse)]
        node: Alias,
        #[arg(value_parser = AppId::parse)]
        app: AppId,
        port: u16,
    },
    #[command(about = "Create a new approval key; every node then needs replace-key")]
    NewKey,
    #[command(about = "Give a node the current approval key, with an invite from standard input")]
    ReplaceKey,
}

pub async fn execute<K: ClientKeys, C: Consent, D: RelayDialers>(
    command: Command,
    toolkit: &Toolkit<K, C, D>,
    input: &mut (impl BufRead + Send),
    output: &mut (impl Write + Send),
) -> Result<(), ActionError> {
    match command {
        Command::Enrol { alias } => {
            let invite = read_invite(input)?;
            let code = |code: &str| show_code(output, code);
            let (alias, enrolled) = toolkit.enrol(&invite, alias, code).await?;
            let role = role_name(enrolled.role);
            writeln!(output, "enrolled at {alias} as {role}")?;
        }
        Command::Status { json: true } => {
            serde_json::to_writer_pretty(&mut *output, &toolkit.report().await?)
                .map_err(std::io::Error::from)?;
            writeln!(output)?;
        }
        Command::Status { json: false } => write!(output, "{}", toolkit.report().await?)?,
        Command::Open {
            node,
            app,
            seconds: duration_s,
        } => ask(toolkit, &node, &Ask::Open { app, duration_s }, output).await?,
        Command::Renew {
            node,
            app,
            seconds: duration_s,
        } => ask(toolkit, &node, &Ask::Renew { app, duration_s }, output).await?,
        Command::Revoke { node, client } => {
            ask(toolkit, &node, &Ask::Revoke { client }, output).await?;
        }
        Command::Close { node, app } => {
            let text = match toolkit.close(&node, &app).await? {
                true => "closed",
                false => "it was not open",
            };
            writeln!(output, "{text}")?;
        }
        Command::Lock { node } => {
            let closed = toolkit.lock(&node).await?;
            writeln!(output, "locked, {closed} open access closed")?;
        }
        Command::Clients { node } => {
            for client in toolkit.clients(&node).await? {
                let role = role_name(client.role);
                writeln!(output, "{} {role} {}", client.client, client.name)?;
            }
        }
        Command::History { node, before } => {
            for line in toolkit.history(&node, before).await? {
                writeln!(output, "{line}")?;
            }
        }
        Command::Forget { node } => {
            toolkit.registry.update(|registry| registry.remove(&node))?;
        }
        Command::Port { node, app, port } => {
            toolkit
                .registry
                .update(|registry| registry.set_port(&node, &app, port))?;
        }
        Command::NewKey => {
            let key = toolkit.keys.create_approval().await?;
            let id = ClientId::from(key.key().public_key().digest());
            writeln!(output, "approval key {id}")?;
        }
        Command::ReplaceKey => {
            let invite = read_invite(input)?;
            let code = |code: &str| show_code(output, code);
            toolkit.replace_approval_key(&invite, code).await?;
            writeln!(output, "the node has the current approval key")?;
        }
    }
    Ok(())
}

async fn ask<K: ClientKeys, C: Consent, D: RelayDialers>(
    toolkit: &Toolkit<K, C, D>,
    node: &Alias,
    ask: &Ask,
    output: &mut impl Write,
) -> Result<(), ActionError> {
    let text = toolkit.ask(node, ask).await?.map_or_else(
        || "done".to_owned(),
        |grant| format!("open for {}", show_seconds(grant.remaining_s)),
    );
    Ok(writeln!(output, "{text}")?)
}

fn read_invite(input: &mut impl BufRead) -> Result<String, ActionError> {
    let mut invite = String::new();
    input.take(MAX_INVITE_CHARS).read_line(&mut invite)?;
    Ok(invite)
}

fn show_code(output: &mut impl Write, code: &str) -> std::io::Result<()> {
    writeln!(
        output,
        "Compare this code with the node and confirm it there: {code}"
    )?;
    output.flush()
}
