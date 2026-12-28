use std::io::Read as _;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::Context;
use node_release::root::Root;
use rustix::process::{Pid, getppid};
use tokio::signal::unix::{Signal, SignalKind, signal};

use super::autostart::is_on;
use super::environment::marker;
use super::process::{Family, find, heirs, table};
use crate::config::NodeConfig;
use crate::launch::{Part, open_log, own_program};
use crate::process::{Process, clean, own_account};
use crate::record::Record;

const ID: &str = "/usr/bin/id";
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

const LAUNCHER_MARK: &str = "AGENT_HUB_LAUNCHER";

#[must_use]
pub fn launched() -> bool {
    std::env::var_os(LAUNCHER_MARK).is_some()
}

pub fn still_wanted(root: &Root, config: &NodeConfig) -> anyhow::Result<bool> {
    is_on(root, &config.owner.home)
}

fn launcher_is_gone() -> bool {
    launched() && getppid().is_none_or(Pid::is_init)
}

pub struct Group(Family);

impl Group {
    pub fn start(command: &mut Command) -> anyhow::Result<(Child, Self)> {
        let child = command.spawn()?;
        let family = Family::of(find(child.id())?);
        Ok((child, Self(family)))
    }

    #[must_use]
    pub fn members(&self) -> Vec<Process> {
        self.0.members()
    }

    pub async fn end(self, root: &Root, part: Part) -> anyhow::Result<()> {
        let mut family = self.0;
        if part == Part::T3 {
            family = family.with(heirs(&marker(root))?);
        }
        family.end().await
    }
}

pub fn look<'a>(groups: impl Iterator<Item = &'a mut Group>) -> anyhow::Result<()> {
    let table = table()?;
    for group in groups {
        group.0.refresh(&table);
    }
    Ok(())
}

pub async fn end_all(
    root: &Root,
    running: impl Iterator<Item = (Child, Group)>,
) -> anyhow::Result<()> {
    let (mut children, groups): (Vec<_>, Vec<_>) = running.unzip();
    let all = groups.iter().flat_map(Group::members);
    let ended = Family::of(all).with(heirs(&marker(root))?).end().await;
    for child in &mut children {
        child.try_wait()?;
    }
    ended
}

#[must_use]
pub fn explain(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;

    match status.signal() {
        Some(9) => "killed by macOS, a security program or a person".to_owned(),
        _ => status.to_string(),
    }
}

pub fn leave_the_terminal() -> anyhow::Result<()> {
    let _already_leader = rustix::process::setsid();
    Ok(())
}

pub async fn session_ended() -> Option<bool> {
    let mut id = tokio::process::Command::from(clean(ID, &["-un"]));
    let answer = id.stdin(Stdio::null()).kill_on_drop(true).output();
    let output = tokio::time::timeout(ANSWERS_WITHIN, answer)
        .await
        .ok()?
        .ok()?;
    let number = own_account().ok()?;
    output
        .status
        .success()
        .then(|| output.stdout.trim_ascii() == number.as_bytes())
}

pub struct Host {
    own: Option<Process>,
    watcher: Child,
    terminated: Signal,
    interrupted: Signal,
}

impl Host {
    pub fn new(root: &Root) -> anyhow::Result<Self> {
        let own = find(std::process::id())?;
        Ok(Self {
            watcher: watch(root, own.as_ref())?,
            own,
            terminated: signal(SignalKind::terminate())?,
            interrupted: signal(SignalKind::interrupt())?,
        })
    }

    #[must_use]
    pub const fn own(&self) -> Option<&Process> {
        self.own.as_ref()
    }

    pub async fn asked_to_stop(&mut self) {
        if launcher_is_gone() {
            println!("the launcher is gone");
            return;
        }
        tokio::select! {
            _ = self.terminated.recv() => {}
            _ = self.interrupted.recv() => {}
        }
    }

    pub fn keep_watched(&mut self, root: &Root) -> anyhow::Result<()> {
        if self.watcher.try_wait()?.is_some() {
            self.watcher = watch(root, self.own.as_ref())?;
        }
        Ok(())
    }
}

fn watch(root: &Root, supervisor: Option<&Process>) -> anyhow::Result<Child> {
    let supervisor = supervisor.context("the supervisor is not in the process list")?;
    let log = open_log(root, "supervisor")?;
    own_program(root, "watch")?
        .command()
        .arg(serde_json::to_string(supervisor)?)
        .stdin(Stdio::piped())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .context("cannot start the watcher")
}

pub async fn watch_over(root: &Root, supervisor: &Process) -> anyhow::Result<()> {
    leave_the_terminal()?;
    let mut nothing = Vec::new();
    std::io::stdin().read_to_end(&mut nothing)?;
    let record = Record::load(root)?;
    if record.supervisor.as_ref() == Some(supervisor) {
        println!("the supervisor is gone, its parts are stopped");
        Family::of(record.family)
            .with(heirs(&marker(root))?)
            .end()
            .await?;
    }
    Ok(())
}
