use std::io::ErrorKind;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use node_release::system::{remove_if_present, replace_file};
use t3_adapter::tasks::TaskStore;

use super::clients::open_grants;
use crate::config::NodeConfig;
use crate::files::write;
use crate::launch::{Part, private_directory};
use crate::layout::{ASSISTANT_DIRECTORY, ASSISTANT_SWITCH, CONFIG, TASKS_STATE};
use crate::lifecycle::Lifecycle;
use crate::process::wait;
use crate::record::Record;

const ON: &str = "on\n";
const ENDING: &str = "ending\n";
const STARTED_WITHIN: Duration = Duration::from_secs(30);
const STOPPED_WITHIN: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_secs(3);
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Off,
    Ending,
    On,
}

impl Switch {
    pub fn read(root: &Root) -> anyhow::Result<Self> {
        match std::fs::read(root.path(ASSISTANT_SWITCH)) {
            Ok(text) if text == ON.as_bytes() => Ok(Self::On),
            Ok(_) => Ok(Self::Ending),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::Off),
            Err(error) => Err(error).context("cannot read the switch of the assistant"),
        }
    }

    pub fn save(self, root: &Root) -> anyhow::Result<()> {
        let path = root.path(ASSISTANT_SWITCH);
        let text = match self {
            Self::Off => {
                return remove_if_present(&path).context("cannot switch the assistant off");
            }
            Self::Ending => ENDING,
            Self::On => ON,
        };
        private_directory(&root.path(ASSISTANT_DIRECTORY))?;
        replace_file(&path, text.as_bytes(), 0o600, |_| Ok(()))
            .context("cannot write the switch of the assistant")
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ending => "ending, run `assistant off` again",
            Self::On => "on",
        }
    }
}

pub fn on(node: &Lifecycle<'_>) -> anyhow::Result<String> {
    let before = Switch::read(node.root)?;
    if let Err(error) = change(node, Switch::On) {
        change(node, before).context("the assistant was not switched back")?;
        return Err(error);
    }
    if !node.control.is_running()? {
        return Ok("the assistant is on and begins with the next start".to_owned());
    }
    let started = || parts(node.root, |found| found == Part::ASSISTANT.len());
    ensure!(
        within(STARTED_WITHIN, started)?,
        "the assistant does not start: read logs/tasks.log and logs/tasks-pairing.log"
    );
    let starts = starts(node.root)?;
    std::thread::sleep(SETTLE);
    ensure!(
        starts == self::starts(node.root)?,
        "the assistant starts again and again: read logs/tasks.log"
    );
    Ok("the assistant is on".to_owned())
}

pub fn off(node: &Lifecycle<'_>) -> anyhow::Result<String> {
    if Switch::read(node.root)? == Switch::Off {
        return Ok("the assistant is off already".to_owned());
    }
    change(node, Switch::Ending)?;
    if node.control.is_running()? {
        let no_grants = || Ok(open_grants(node.root)? == 0);
        ensure!(
            within(STOPPED_WITHIN, no_grants)?,
            "the guard did not close the access of the assistant: use lock"
        );
        wait_for_tasks(node.root)?;
    }
    Switch::Off.save(node.root)?;
    if node.control.is_running()? {
        ensure!(
            within(STOPPED_WITHIN, || parts(node.root, |found| found == 0))?,
            "the parts of the assistant do not end: read logs/supervisor.log"
        );
    }
    Ok("the assistant is off".to_owned())
}

fn change(node: &Lifecycle<'_>, switch: Switch) -> anyhow::Result<()> {
    switch.save(node.root)?;
    let config = NodeConfig::load(&node.root.path(CONFIG))?;
    write(node.root, node.system, &config)
}

fn wait_for_tasks(root: &Root) -> anyhow::Result<()> {
    let mut quiet = 0;
    let stopped = within(STOPPED_WITHIN, || {
        quiet = if unfinished(root)? == 0 { quiet + 1 } else { 0 };
        Ok(quiet == 3)
    })?;
    if !stopped {
        bail!(
            "{} tasks did not stop yet; no new ones can start: run this again or stop them in T3",
            unfinished(root)?
        );
    }
    Ok(())
}

fn unfinished(root: &Root) -> anyhow::Result<usize> {
    let folder = root.path(TASKS_STATE);
    if !folder.is_dir() {
        return Ok(0);
    }
    wait(async { Ok(TaskStore::in_folder(&folder)?.active().await?.len()) })
}

fn parts(root: &Root, wanted: impl Fn(usize) -> bool) -> anyhow::Result<bool> {
    let record = Record::load(root)?;
    let running = Part::ASSISTANT.iter().filter(|part| {
        let state = record.parts.get(part);
        state.is_some_and(|state| state.process.is_some())
    });
    Ok(wanted(running.count()))
}

fn starts(root: &Root) -> anyhow::Result<Vec<u32>> {
    let record = Record::load(root)?;
    let states = Part::ASSISTANT.iter().map(|part| record.parts.get(part));
    Ok(states
        .map(|state| state.map_or(0, |state| state.starts))
        .collect())
}

fn within(
    limit: Duration,
    mut reached: impl FnMut() -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let started = Instant::now();
    while !reached()? {
        if started.elapsed() > limit {
            return Ok(false);
        }
        std::thread::sleep(PAUSE);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{ASSISTANT_APP, GUARD_CONFIG};
    use crate::lifecycle::tests::Fixture;

    fn is_offered(node: &Fixture) -> bool {
        let guard = std::fs::read_to_string(node.root.path(GUARD_CONFIG)).expect("guard");
        guard.contains(ASSISTANT_APP)
    }

    #[test]
    fn the_assistant_is_off_until_the_owner_says_otherwise() {
        let node = Fixture::new();
        node.install("0.1.0").expect("install");
        assert_eq!(Switch::read(&node.root).expect("read"), Switch::Off);
        assert!(!is_offered(&node));
        for _ in 0..2 {
            node.run(on).expect("on");
            assert_eq!(Switch::read(&node.root).expect("read"), Switch::On);
            assert!(is_offered(&node));
        }
        for _ in 0..2 {
            node.run(off).expect("off");
            assert_eq!(Switch::read(&node.root).expect("read"), Switch::Off);
            assert!(!is_offered(&node));
        }
        assert!(node.control.calls.borrow().is_empty());
    }

    #[test]
    fn a_damaged_switch_offers_nothing() {
        let node = Fixture::new();
        node.install("0.1.0").expect("install");
        node.run(on).expect("on");
        std::fs::write(node.root.path(ASSISTANT_SWITCH), "yes").expect("write");
        assert_eq!(Switch::read(&node.root).expect("read"), Switch::Ending);
        node.install("0.1.0").expect("again");
        assert!(!is_offered(&node));
    }

    #[test]
    fn an_update_keeps_the_switch() {
        let node = Fixture::new();
        node.install("0.1.0").expect("install");
        node.run(on).expect("on");
        node.update("0.2.0").expect("update");
        assert!(is_offered(&node));
    }
}
