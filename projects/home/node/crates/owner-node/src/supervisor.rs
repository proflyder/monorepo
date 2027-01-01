use std::process::Child;
use std::time::Duration;

use anyhow::{Context, ensure};
use node_release::root::Root;
use node_release::system::remove_if_present;
use tokio::time::{Instant, MissedTickBehavior, interval};

use crate::assistant::switch::Switch;
use crate::config::NodeConfig;
use crate::files::create_folders;
use crate::launch::{Part, launch, open_log, prepare};
use crate::layout::{CONFIG, SUPERVISOR_LOCK, TEMPORARY};
use crate::process::find;
use crate::record::{PartRecord, Record, hold_supervisor_lock};
use crate::system::process::end_leftovers;
use crate::system::supervision::{
    Group, Host, end_all, explain, launched, leave_the_terminal, look, session_ended, still_wanted,
};

const TICK: Duration = Duration::from_millis(500);
const LOOK: Duration = Duration::from_secs(1);
const SESSION_LOOK: Duration = Duration::from_secs(60);
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
const STEADY: Duration = Duration::from_secs(60);

struct Kept {
    part: Part,
    running: Option<(Child, Group)>,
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

impl Kept {
    fn new(part: Part) -> Self {
        let now = Instant::now();
        Self {
            part,
            running: None,
            since: now,
            next: now,
            failures: 0,
            record: PartRecord::default(),
        }
    }

    fn start(&mut self, root: &Root, config: &NodeConfig) -> anyhow::Result<()> {
        prepare(self.part, root, config)?;
        let log = open_log(root, self.part.name())?;
        let mut command = launch(self.part, root, config)?.command();
        command.stdout(log.try_clone()?).stderr(log);
        let (child, group) = Group::start(&mut command)
            .with_context(|| format!("cannot start {}", self.part.name()))?;
        self.since = Instant::now();
        self.record.starts += 1;
        self.record.process = find(child.id())?;
        self.running = Some((child, group));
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
    }

    async fn tend(&mut self, root: &Root, config: &NodeConfig) -> anyhow::Result<bool> {
        if let Some((mut child, group)) = self.running.take() {
            let Some(status) = child.try_wait()? else {
                self.running = Some((child, group));
                return Ok(false);
            };
            self.ended(explain(status));
            group.end(root, self.part).await?;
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
    host: Host,
    parts: Vec<Kept>,
    session_ended: Option<bool>,
    saved: Record,
}

impl Supervisor<'_> {
    fn save(&mut self) -> anyhow::Result<()> {
        let record = Record {
            supervisor: self.host.own().cloned(),
            parts: self
                .parts
                .iter()
                .map(|kept| (kept.part, kept.record.clone()))
                .collect(),
            family: self
                .parts
                .iter()
                .filter_map(|kept| kept.running.as_ref())
                .flat_map(|(_, group)| group.members())
                .collect(),
            session_ended: self.session_ended,
        };
        if record != self.saved {
            record.save(self.root)?;
            self.saved = record;
        }
        Ok(())
    }

    async fn follow_the_switches(&mut self) -> anyhow::Result<()> {
        let assistant = Switch::read(self.root)? != Switch::Off;
        self.keep(&Part::ASSISTANT, assistant).await?;
        #[cfg(unix)]
        self.keep(&Part::BACKUP, crate::backup::is_on(self.root))
            .await?;
        Ok(())
    }

    async fn keep(&mut self, parts: &[Part], wanted: bool) -> anyhow::Result<()> {
        let is_one = |kept: &Kept| parts.contains(&kept.part);
        if wanted == self.parts.iter().any(is_one) {
            return Ok(());
        }
        if wanted {
            self.parts.extend(parts.iter().copied().map(Kept::new));
            return Ok(());
        }
        let (ended, kept) = std::mem::take(&mut self.parts)
            .into_iter()
            .partition(is_one);
        self.parts = kept;
        for Kept { part, running, .. } in ended {
            if let Some((mut child, group)) = running {
                group.end(self.root, part).await?;
                child.wait()?;
            }
        }
        self.save()
    }

    fn look(&mut self) -> anyhow::Result<()> {
        let running = self.parts.iter_mut();
        look(running.filter_map(|kept| Some(&mut kept.running.as_mut()?.1)))
    }

    async fn work(&mut self) -> anyhow::Result<()> {
        let mut ticks = interval(TICK);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut looked = Instant::now();
        let mut asked = None;
        #[cfg(unix)]
        let mut space = crate::system::space::Space::default();
        loop {
            tokio::select! {
                () = self.host.asked_to_stop() => return Ok(()),
                _ = ticks.tick() => {}
            }
            if asked.is_none_or(|asked: Instant| asked.elapsed() > SESSION_LOOK) {
                self.session_ended = session_ended().await.or(self.session_ended);
                #[cfg(unix)]
                space.look(self.root.base()).await;
                asked = Some(Instant::now());
            }
            self.follow_the_switches().await?;
            for index in 0..self.parts.len() {
                if self.parts[index].tend(self.root, &self.config).await? {
                    self.save()?;
                }
            }
            #[cfg(unix)]
            self.host.keep_watched(self.root)?;
            if looked.elapsed() > LOOK {
                ensure!(
                    self.root.path(SUPERVISOR_LOCK).exists(),
                    "the folder of the node is gone"
                );
                self.look()?;
                self.save()?;
                looked = Instant::now();
            }
        }
    }

    async fn end(&mut self) -> anyhow::Result<()> {
        self.look()?;
        let running = self.parts.iter_mut();
        end_all(self.root, running.filter_map(|kept| kept.running.take())).await?;
        Record::default().save(self.root)
    }
}

pub async fn supervise(root: &Root) -> anyhow::Result<()> {
    leave_the_terminal()?;
    let Some(_lock) = hold_supervisor_lock(root)? else {
        ensure!(!launched(), "another supervisor runs");
        println!("another supervisor runs");
        return Ok(());
    };
    let config = NodeConfig::load(&root.path(CONFIG))?;
    if launched() {
        if !still_wanted(root, &config)? {
            println!("autostart is off");
            return Ok(());
        }
        end_leftovers(root, Record::load(root)?.family).await?;
    }
    remove_if_present(&root.path(TEMPORARY))?;
    create_folders(root)?;
    let mut supervisor = Supervisor {
        root,
        config,
        host: Host::new(root)?,
        parts: Part::ALWAYS.into_iter().map(Kept::new).collect(),
        session_ended: None,
        saved: Record::default(),
    };
    println!("the supervisor runs as process {}", std::process::id());
    let worked = supervisor.work().await;
    supervisor.end().await?;
    println!("the supervisor stops");
    worked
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
