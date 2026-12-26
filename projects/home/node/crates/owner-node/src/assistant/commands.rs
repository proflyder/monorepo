use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Context;
use clap::{Args, Subcommand};
use node_release::root::Root;
use serde::de::DeserializeOwned;
use serde_json::Value;
use t3_adapter::t3::Mode;
use t3_adapter::tasks::{AllowList, ClientRules, Limits, Target, Workspace};

use super::clients::{Client, ask_guard, enrolled, named};
use super::switch::{off, on};
use super::targets::{Offer, alias_of, load, project_in, projects, save, target};
use crate::config::NodeConfig;
use crate::layout::{ASSISTANT_APP, CONFIG};
use crate::lifecycle::Lifecycle;

#[derive(Subcommand)]
pub enum AssistantCommand {
    #[command(about = "Enrol an assistant: shows a text for it and asks for a confirmation")]
    Invite {
        #[arg(long)]
        name: String,
    },
    #[command(flatten)]
    Change(AssistantChange),
}

#[derive(Subcommand)]
pub enum AssistantChange {
    #[command(about = "Let enrolled assistants start agents in the listed projects")]
    On,
    #[command(about = "Close the access, stop the tasks and switch this part off")]
    Off,
    #[command(about = "List the assistants with their limits and targets")]
    Clients,
    #[command(about = "Change how much an assistant may do")]
    Limits(NewLimits),
    #[command(about = "Close the access of an assistant; the owner opens it again in Home")]
    Revoke {
        #[arg(help = "Name or id")]
        client: String,
    },
    #[command(about = "Remove an assistant with its access and targets")]
    Remove {
        #[arg(help = "Name or id")]
        client: String,
    },
    #[command(subcommand, about = "Choose the projects of an assistant")]
    Target(TargetCommand),
}

#[derive(Args)]
pub struct NewLimits {
    #[arg(help = "Name or id")]
    client: String,
    #[arg(long, help = "Unfinished tasks at the same time")]
    running: Option<u32>,
    #[arg(long)]
    starts_per_day: Option<u32>,
    #[arg(long)]
    hours_per_task: Option<u32>,
}

#[derive(Subcommand)]
pub enum TargetCommand {
    #[command(about = "Add a project of T3, or replace the target with the same name")]
    Add(NewTarget),
    #[command(about = "Take a target away; its running tasks go on")]
    Remove {
        #[arg(long, help = "Name or id")]
        client: String,
        name: String,
    },
}

#[derive(Args)]
pub struct NewTarget {
    #[arg(long, help = "Name or id")]
    client: String,
    #[arg(long, help = "Folder of a project that T3 knows")]
    folder: PathBuf,
    #[arg(
        long,
        help = "What the assistant calls it; the name of the folder when not given"
    )]
    name: Option<String>,
    #[arg(
        long = "agent",
        required = true,
        value_name = "AGENT:MODEL[:EFFORT,...]",
        help = "Allowed agent, repeatable; the first one with its first effort is the default"
    )]
    agents: Vec<Offer>,
    #[arg(
        long,
        value_parser = word::<Mode>,
        default_value = "approval-required",
        help = "approval-required, auto-accept-edits or auto"
    )]
    mode: Mode,
    #[arg(
        long,
        value_parser = word::<Workspace>,
        default_value = "worktree",
        help = "worktree for a new working copy, project for the folder itself"
    )]
    workspace: Workspace,
}

pub const fn invitation(name: &str) -> [&str; 7] {
    [
        "--name",
        name,
        "--role",
        "assistant",
        "--app",
        ASSISTANT_APP,
        "--allow-unattested",
    ]
}

fn word<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_value(Value::String(text.to_owned())).map_err(|error| error.to_string())
}

pub fn run(node: &Lifecycle<'_>, command: AssistantChange) -> anyhow::Result<String> {
    let root = node.root;
    match command {
        AssistantChange::On => on(node),
        AssistantChange::Off => off(node),
        AssistantChange::Clients => Ok(describe(&enrolled(root)?, &load(root)?)),
        AssistantChange::Limits(limits) => limit(root, &limits),
        AssistantChange::Revoke { client } => {
            let client = named(enrolled(root)?, &client)?;
            ask_guard(root, "close-grant", &[&client.id, ASSISTANT_APP])
        }
        AssistantChange::Remove { client } => remove(root, &client),
        AssistantChange::Target(TargetCommand::Add(target)) => add(root, &target),
        AssistantChange::Target(TargetCommand::Remove { client, name }) => {
            let client = named(enrolled(root)?, &client)?;
            let mut list = load(root)?;
            let rules = list.clients.entry(client.id).or_default();
            let known = rules.targets.remove(&name).is_some();
            save(root, &list)?;
            Ok(if known { "removed" } else { "was not there" }.to_owned())
        }
    }
}

fn limit(root: &Root, wanted: &NewLimits) -> anyhow::Result<String> {
    let client = named(enrolled(root)?, &wanted.client)?;
    let mut list = load(root)?;
    let limits = &mut list.clients.entry(client.id).or_default().limits;
    *limits = Limits {
        running: wanted.running.unwrap_or(limits.running),
        starts_per_day: wanted.starts_per_day.unwrap_or(limits.starts_per_day),
        hours_per_task: wanted.hours_per_task.unwrap_or(limits.hours_per_task),
    };
    let text = limits_of(*limits);
    save(root, &list)?;
    Ok(text)
}

fn remove(root: &Root, client: &str) -> anyhow::Result<String> {
    let client = named(enrolled(root)?, client)?;
    ask_guard(root, "revoke", &[&client.id])?;
    let mut list = load(root).context("the client is removed, its targets are not")?;
    list.clients.remove(&client.id);
    save(root, &list)?;
    Ok(format!("removed {}", client.name))
}

fn add(root: &Root, wanted: &NewTarget) -> anyhow::Result<String> {
    let client = named(enrolled(root)?, &wanted.client)?;
    let name = match &wanted.name {
        Some(name) => name.clone(),
        None => alias_of(&wanted.folder)?,
    };
    let config = NodeConfig::load(&root.path(CONFIG))?;
    let project = project_in(projects(root, &config)?, &wanted.folder)?;
    let target = target(
        &config,
        project,
        &wanted.agents,
        wanted.mode,
        wanted.workspace,
    )?;
    let mut list = load(root)?;
    let rules = list.clients.entry(client.id).or_default();
    let text = target_of(&name, &target);
    rules.targets.insert(name, target);
    save(root, &list)?;
    Ok(format!("{} may use {text}", client.name))
}

fn describe(clients: &[Client], list: &AllowList) -> String {
    let mut text = String::new();
    for client in clients {
        let none = ClientRules::default();
        let rules = list.clients.get(&client.id).unwrap_or(&none);
        let _ = writeln!(text, "{}  {}", client.name, client.id);
        let _ = writeln!(text, "  {}", limits_of(rules.limits));
        for (name, target) in &rules.targets {
            let _ = writeln!(text, "  target {}", target_of(name, target));
        }
    }
    if text.is_empty() {
        "no assistant is enrolled: use invite".to_owned()
    } else {
        text.trim_end().to_owned()
    }
}

fn limits_of(limits: Limits) -> String {
    format!(
        "{} tasks at once, {} starts a day, {} hours per task",
        limits.running, limits.starts_per_day, limits.hours_per_task
    )
}

fn target_of(name: &str, target: &Target) -> String {
    let workspace = match target.workspace {
        Workspace::Worktree => "new working copy",
        Workspace::Project => "project folder",
    };
    let agents = target.agents.iter().map(|agent| {
        let efforts = agent.effort.iter().flat_map(|effort| &effort.values);
        let efforts: Vec<_> = efforts.map(String::as_str).collect();
        format!("{} {} {}", agent.provider, agent.model, efforts.join(","))
            .trim_end()
            .to_owned()
    });
    format!(
        "{name}: project {}, {}, {workspace}, {}",
        target.project.as_str(),
        target.mode.as_str(),
        agents.collect::<Vec<_>>().join("; ")
    )
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Line {
        #[command(subcommand)]
        command: AssistantCommand,
    }

    fn parse(line: &str) -> Option<AssistantCommand> {
        Line::try_parse_from(format!("hub {line}").split(' '))
            .ok()
            .map(|line| line.command)
    }

    #[test]
    fn a_new_target_asks_the_owner_and_works_in_a_copy_unless_told_otherwise() {
        let line = "target add --client work --folder /a --agent claude:m:low,high";
        let Some(AssistantCommand::Change(AssistantChange::Target(TargetCommand::Add(target)))) =
            parse(line)
        else {
            panic!("no target");
        };
        assert_eq!(target.mode, Mode::ApprovalRequired);
        assert_eq!(target.workspace, Workspace::Worktree);
        assert!(parse(&format!("{line} --mode auto --workspace project")).is_some());
        for bad in ["--mode full-access", "--workspace root", "--agent other:m"] {
            assert!(parse(&format!("{line} {bad}")).is_none(), "{bad}");
        }
        assert!(parse("target add --client work --folder /a").is_none());
    }

    #[test]
    fn the_list_names_everything_a_client_may_do() {
        let client = Client {
            id: "a".repeat(32),
            name: "work".to_owned(),
        };
        let list = format!(
            r#"{{"clients":{{"{}":{{"targets":{{"app":{{"project":"p-1","mode":"auto",
            "agents":[{{"provider":"codex","model":"m"}}]}}}}}}}}}}"#,
            client.id
        );
        let list = AllowList::parse(list.as_bytes()).expect("list");
        let text = describe(&[client], &list);
        assert!(text.contains("2 tasks at once, 20 starts a day, 2 hours per task"));
        assert!(text.contains("target app: project p-1, auto, new working copy, codex m"));
        assert!(describe(&[], &list).contains("invite"));
    }
}
