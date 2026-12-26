use std::io::Read;
use std::process::{Child, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::remove_if_present;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::{Instant, MissedTickBehavior, interval};

use crate::config::NodeConfig;
use crate::environment::marker;
use crate::launch::{Part, launch, open_log, own_program, prepare, private_directory};
use crate::layout::{CONFIG, SUPERVISOR_LOCK, TEMPORARY};
use crate::process::{Family, Process, Row, find, heirs, table};
use crate::record::{PartRecord, Record, hold_supervisor_lock};

const TICK: Duration = Duration::from_millis(500);
const LOOK: Duration = Duration::from_secs(1);
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
const STEADY: Duration = Duration::from_secs(60);

struct Kept {
    part: Part,
    child: Option<Child>,
    family: Family,
    since: Instant,
    next: Instant,
    failures: u32,
    record: PartRecord,
}

#[must_use]
fn pause(failures: u32) -> Duration {
    FIRST_PAUSE
        .saturating_mul(2_u32.saturating_pow(failures))
        .min(LONGEST_PAUSE)
}

fn explain(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;

    match status.signal() {
        Some(9) => "killed by macOS, a security program or a person".to_owned(),
        _ => status.to_string(),
    }
}

impl Kept {
    fn new(part: Part) -> Self {
        let now = Instant::now();
        Self {
            part,
            child: None,
            family: Family::default(),
            since: now,
            next: now,
            failures: 0,
            record: PartRecord::default(),
        }
    }

    fn start(&mut self, root: &Root, config: &NodeConfig) -> anyhow::Result<()> {
        prepare(self.part, root, config)?;
        let log = open_log(root, self.part.name())?;
        let child = launch(self.part, root, config)
            .command()
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()
            .with_context(|| format!("cannot start {}", self.part.name()))?;
        self.since = Instant::now();
        self.record.starts += 1;
        let process = find(child.id())?;
        self.child = Some(child);
        self.family = Family::of(process.clone());
        self.record.process = process;
        Ok(())
    }

    fn ended(&mut self, reason: String) {
        if self.since.elapsed() > STEADY {
            self.failures = 0;
        }
        self.next = Instant::now() + pause(self.failures);
        self.failures += 1;
        println!("{} ended: {reason}", self.part.name());
        self.record.last_end = Some(reason);
        self.record.process = None;
        self.child = None;
    }

    async fn tend(&mut self, root: &Root, config: &NodeConfig) -> anyhow::Result<bool> {
        if let Some(child) = &mut self.child {
            let Some(status) = child.try_wait()? else {
                return Ok(false);
            };
            self.ended(explain(status));
            let mut family = std::mem::take(&mut self.family);
            if self.part == Part::T3 {
                family = family.with(heirs(&marker(root))?);
            }
            family.end().await?;
            return Ok(true);
        }
        if Instant::now() < self.next {
            return Ok(false);
        }
        if let Err(error) = self.start(root, config) {
            self.ended(format!("{error:#}"));
        }
        Ok(true)
    }
}

struct Supervisor<'a> {
    root: &'a Root,
    config: NodeConfig,
    own: Option<Process>,
    parts: Vec<Kept>,
    saved: Record,
    watcher: Child,
}

impl Supervisor<'_> {
    fn save(&mut self) -> anyhow::Result<()> {
        let record = Record {
            supervisor: self.own.clone(),
            parts: self
                .parts
                .iter()
                .map(|kept| (kept.part, kept.record.clone()))
                .collect(),
            family: self
                .parts
                .iter()
                .flat_map(|kept| kept.family.members())
                .collect(),
        };
        if record != self.saved {
            record.save(self.root)?;
            self.saved = record;
        }
        Ok(())
    }

    fn look(&mut self, table: &[Row]) {
        for kept in &mut self.parts {
            kept.family.refresh(table);
        }
    }

    async fn work(&mut self) -> anyhow::Result<()> {
        let mut stop = signal(SignalKind::terminate())?;
        let mut interrupted = signal(SignalKind::interrupt())?;
        let mut ticks = interval(TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut looked = Instant::now();
        loop {
            tokio::select! {
                _ = stop.recv() => return Ok(()),
                _ = interrupted.recv() => return Ok(()),
                _ = ticks.tick() => {}
            }
            for index in 0..self.parts.len() {
                if self.parts[index].tend(self.root, &self.config).await? {
                    self.save()?;
                }
            }
            if self.watcher.try_wait()?.is_some() {
                self.watcher = watch(self.root, self.own.as_ref())?;
            }
            if looked.elapsed() > LOOK {
                ensure!(
                    self.root.path(SUPERVISOR_LOCK).exists(),
                    "the folder of the node is gone"
                );
                self.look(&table()?);
                self.save()?;
                looked = Instant::now();
            }
        }
    }

    async fn end(&mut self) -> anyhow::Result<()> {
        self.look(&table()?);
        let all = self.parts.iter().flat_map(|kept| kept.family.members());
        let ending = Family::of(all).with(heirs(&marker(self.root))?).end().await;
        for kept in &mut self.parts {
            if let Some(child) = &mut kept.child {
                child.try_wait()?;
            }
        }
        ending?;
        Record::default().save(self.root)
    }
}

fn watch(root: &Root, supervisor: Option<&Process>) -> anyhow::Result<Child> {
    let supervisor = supervisor.context("the supervisor is not in the process list")?;
    let log = open_log(root, "supervisor")?;
    own_program(root, "watch")
        .command()
        .arg(serde_json::to_string(supervisor)?)
        .stdin(Stdio::piped())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .context("cannot start the watcher")
}

pub async fn supervise(root: &Root) -> anyhow::Result<()> {
    let _already_leader = rustix::process::setsid();
    let Some(_lock) = hold_supervisor_lock(root)? else {
        println!("another supervisor runs");
        return Ok(());
    };
    let config = NodeConfig::load(&root.path(CONFIG))?;
    remove_if_present(&root.path(TEMPORARY))?;
    private_directory(&root.path(TEMPORARY))?;
    let own = find(std::process::id())?;
    let mut supervisor = Supervisor {
        root,
        config,
        watcher: watch(root, own.as_ref())?,
        own,
        parts: Part::ALL.into_iter().map(Kept::new).collect(),
        saved: Record::default(),
    };
    println!("the supervisor runs as process {}", std::process::id());
    let worked = supervisor.work().await;
    supervisor.end().await?;
    println!("the supervisor stops");
    worked
}

pub async fn watch_over(root: &Root, supervisor: &Process) -> anyhow::Result<()> {
    let _already_leader = rustix::process::setsid();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_grows_to_a_minute() {
        let pauses: Vec<_> = (0..9).map(|failures| pause(failures).as_secs()).collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(pause(u32::MAX), LONGEST_PAUSE);
    }
}
