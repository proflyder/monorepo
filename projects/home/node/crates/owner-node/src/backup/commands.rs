use std::path::PathBuf;

use anyhow::Context;
use clap::Subcommand;
use node_release::root::Root;
use thread_backup::config::Server;
use thread_backup::keys::{PrivateKey, PublicKey};
use thread_backup::restore::{instructions, unpack};

use super::terminal::{ask_for_private_key, show_once};
use super::{backup, complaints, is_on, last_copy, now, off, on, told};
use crate::layout::COMMAND;

#[derive(Subcommand)]
pub enum BackupCommand {
    #[command(about = "Make a pair of keys in this terminal; the private one is shown once")]
    Keygen,
    #[command(about = "Take the public key of `keygen`; prints the SSH key for the server")]
    Init {
        #[arg(long)]
        public_key: String,
    },
    #[command(about = "Ask for the saved private key and try it on the last copy")]
    CheckKey,
    #[command(about = "Set the server that keeps the copies")]
    Server {
        #[arg(long, help = "[ACCOUNT@]HOST[:PORT]")]
        address: String,
        #[arg(long, help = "ssh-ed25519 AAAA...")]
        host_key: String,
    },
    #[command(
        subcommand,
        about = "Choose the projects; a new one is never copied by itself"
    )]
    Project(ProjectCommand),
    #[command(about = "Show what a copy would hold and what not; sends nothing")]
    Plan,
    #[command(about = "Make and send the copy of today")]
    Now,
    #[command(about = "Send a copy every day while the node runs")]
    On,
    #[command(about = "Send nothing by itself")]
    Off,
    #[command(about = "Show the settings, the last copy and what is wrong")]
    Status,
    #[command(about = "Unpack a copy into a new folder; asks for the private key")]
    Restore {
        #[arg(long, help = "File from the server")]
        copy: PathBuf,
        #[arg(long, help = "Folder that does not exist yet")]
        to: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum ProjectCommand {
    #[command(about = "Copy the threads of a project of T3")]
    Add { folder: PathBuf },
    #[command(about = "Leave a project out of new copies")]
    Remove { folder: PathBuf },
}

pub fn run(root: &Root, command: BackupCommand) -> anyhow::Result<bool> {
    match command {
        BackupCommand::Keygen => keygen(root)?,
        BackupCommand::Init { public_key } => {
            let key: PublicKey = public_key.parse()?;
            println!("{}", backup(root)?.init(&key)?);
        }
        BackupCommand::CheckKey => check_key(root)?,
        BackupCommand::Server { address, host_key } => {
            let server = Server::new(&address, &host_key)?;
            println!("copies go to {server}");
            backup(root)?.set_server(server)?;
        }
        BackupCommand::Project(ProjectCommand::Add { folder }) => {
            let folder = backup(root)?.add_project(&folder)?;
            println!("copied from now on: {}", folder.display());
        }
        BackupCommand::Project(ProjectCommand::Remove { folder }) => {
            backup(root)?.remove_project(&folder)?;
            println!("left out of new copies; the server keeps the old ones for weeks");
        }
        BackupCommand::Plan => print!("{}", backup(root)?.plan()?),
        BackupCommand::Now => println!("{}", told(&backup(root)?.now(now()?)?)),
        BackupCommand::On => println!("{}", on(root)?),
        BackupCommand::Off => println!("{}", off(root)?),
        BackupCommand::Status => return status(root),
        BackupCommand::Restore { copy, to } => {
            let to = std::path::absolute(to)?;
            let home = std::env::home_dir().context("the home folder is not known")?;
            let manifest = unpack(&copy, &ask_for_private_key()?, &to)?;
            print!("{}", instructions(&manifest, &to, &home));
        }
    }
    Ok(true)
}

fn keygen(root: &Root) -> anyhow::Result<()> {
    let key = PrivateKey::generate();
    show_once(&key.text())?;
    println!(
        "The private key is gone from this computer. The public one, for this computer:\n\n{command} backup init --public-key {public}\n\nThen `{command} backup check-key` tells whether the saved key fits.",
        command = root.path(COMMAND).display(),
        public = key.public(),
    );
    Ok(())
}

fn check_key(root: &Root) -> anyhow::Result<()> {
    let backup = backup(root)?;
    let checked = backup.check_key(&ask_for_private_key()?)?;
    let what = checked.map_or_else(
        || "a test file; check again after the first copy".to_owned(),
        |copy| format!("the last copy and all its {} files", copy.files.len()),
    );
    println!("the key fits: it opened {what}");
    Ok(())
}

fn status(root: &Root) -> anyhow::Result<bool> {
    let backup = backup(root)?;
    println!("copies    {}", if is_on(root) { "on" } else { "off" });
    let Some(config) = backup.config()? else {
        println!("not set up: use `backup keygen`, then `backup init`");
        return Ok(true);
    };
    let server = config.server.as_ref().map(ToString::to_string);
    println!("server    {}", server.as_deref().unwrap_or("none"));
    for project in &config.projects {
        println!("project   {}", project.display());
    }
    println!("last      {}", last_copy(&backup)?);
    let complaints = complaints(root)?;
    for complaint in &complaints {
        println!("attention {complaint}");
    }
    Ok(complaints.is_empty())
}
