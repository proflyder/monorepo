use std::process::{Child, Command, ExitStatus};
use std::time::Duration;

use anyhow::Context as _;
use node_release::root::Root;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use windows_owner::console::let_children_be_interrupted;
use windows_owner::job::{Breakaway, Job, this_process_ends_with_its_job};

use super::channel::Listener;
use super::layout::{EXIT_KEPT_BY_TERMINAL, SUPERVISOR_CHANNEL};
use super::process::find;
use crate::config::NodeConfig;
use crate::launch::{Part, own_program};
use crate::process::Process;

const POLITE: Duration = Duration::from_secs(10);
const FORCED: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

pub const KEPT_BY_TERMINAL: &str =
    "this terminal does not let a program outlive it: open an ordinary PowerShell window";

#[must_use]
pub const fn session_ended() -> std::future::Ready<Option<bool>> {
    std::future::ready(None)
}

#[must_use]
pub const fn launched() -> bool {
    false
}

pub const fn still_wanted(_: &Root, _: &NodeConfig) -> anyhow::Result<bool> {
    Ok(true)
}

pub struct Group {
    job: Job,
    members: Vec<Process>,
}

impl Group {
    pub fn start(command: &mut Command) -> anyhow::Result<(Child, Self)> {
        let job = Job::ending_with_its_handle(Breakaway::Refused)?;
        let child = job.spawn(command)?;
        let mut group = Self {
            job,
            members: Vec::new(),
        };
        group.look()?;
        Ok((child, group))
    }

    #[must_use]
    pub fn members(&self) -> Vec<Process> {
        self.members.clone()
    }

    fn look(&mut self) -> anyhow::Result<()> {
        self.members.clear();
        for id in self.job.processes()? {
            self.members.extend(find(id)?);
        }
        Ok(())
    }

    pub async fn end(self, _: &Root, _: Part) -> anyhow::Result<()> {
        self.job.end()?;
        let deadline = Instant::now() + FORCED;
        while !self.job.processes()?.is_empty() {
            anyhow::ensure!(
                Instant::now() < deadline,
                "processes {:?} do not end",
                self.job.processes()?
            );
            sleep(POLL).await;
        }
        Ok(())
    }
}

pub fn look<'a>(groups: impl Iterator<Item = &'a mut Group>) -> anyhow::Result<()> {
    for group in groups {
        group.look()?;
    }
    Ok(())
}

pub async fn end_all(
    root: &Root,
    running: impl Iterator<Item = (Child, Group)>,
) -> anyhow::Result<()> {
    let (mut children, groups): (Vec<_>, Vec<_>) = running.unzip();
    for child in &children {
        if let Err(error) = interrupt(root, child.id()) {
            println!("process {} gets no Ctrl+C: {error:#}", child.id());
        }
    }
    let deadline = Instant::now() + POLITE;
    while Instant::now() < deadline && some_run(&mut children)? {
        sleep(POLL).await;
    }
    for group in groups {
        group.job.end()?;
    }
    Ok(())
}

fn some_run(children: &mut [Child]) -> anyhow::Result<bool> {
    let mut run = false;
    for child in children {
        run |= child.try_wait()?.is_none();
    }
    Ok(run)
}

fn interrupt(root: &Root, process: u32) -> anyhow::Result<()> {
    own_program(root, "interrupt")?
        .command()
        .arg(process.to_string())
        .spawn()
        .context("cannot start the helper")?;
    Ok(())
}

#[must_use]
pub fn explain(status: ExitStatus) -> String {
    status.to_string()
}

pub fn leave_the_terminal() -> anyhow::Result<()> {
    if this_process_ends_with_its_job()? {
        println!("{KEPT_BY_TERMINAL}");
        std::process::exit(EXIT_KEPT_BY_TERMINAL.into());
    }
    Ok(())
}

#[must_use]
pub fn was_refused(status: ExitStatus) -> bool {
    status.code() == Some(EXIT_KEPT_BY_TERMINAL.into())
}

pub struct Host {
    own: Option<Process>,
    asked: JoinHandle<()>,
}

impl Host {
    pub fn new(root: &Root) -> anyhow::Result<Self> {
        let all = Job::ending_with_its_handle(Breakaway::Refused)?;
        all.hold_this_process()?;
        std::mem::forget(all);
        let_children_be_interrupted()?;
        let listener = Listener::bind(&root.path(SUPERVISOR_CHANNEL))
            .context("cannot open the channel of the supervisor")?;
        Ok(Self {
            own: find(std::process::id())?,
            asked: tokio::spawn(async move {
                if let Err(error) = listener.accept().await {
                    println!("the channel failed: {error}");
                }
            }),
        })
    }

    #[must_use]
    pub const fn own(&self) -> Option<&Process> {
        self.own.as_ref()
    }

    pub async fn asked_to_stop(&mut self) {
        let _ended = (&mut self.asked).await;
    }
}
