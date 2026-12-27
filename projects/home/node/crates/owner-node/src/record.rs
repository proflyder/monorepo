use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write as _;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use node_release::root::Root;
use node_release::system::replace_file;
use serde::{Deserialize, Serialize};

use crate::launch::Part;
use crate::layout::{CURRENT, LOCK, RECORD, SUPERVISOR_LOCK, SUPERVISOR_PROCESS};
use crate::process::Process;
use crate::system::files::private;

const PATIENCE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRecord {
    pub process: Option<Process>,
    pub starts: u32,
    pub last_end: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub supervisor: Option<Process>,
    pub parts: BTreeMap<Part, PartRecord>,
    pub family: Vec<Process>,
    #[serde(default)]
    pub session_ended: Option<bool>,
}

impl Record {
    pub fn load(root: &Root) -> anyhow::Result<Self> {
        match std::fs::read(root.path(RECORD)) {
            Ok(text) => serde_json::from_slice(&text).context("the process list is damaged"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).context("cannot read the process list"),
        }
    }

    pub fn save(&self, root: &Root) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        replace_file(&root.path(RECORD), &text, 0o600, |_| Ok(()))
            .context("cannot write the process list")
    }
}

pub fn open_lock(root: &Root, path: &str) -> anyhow::Result<File> {
    private()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.path(path))
        .with_context(|| format!("cannot open {}", root.path(path).display()))
}

pub fn lock(root: &Root) -> anyhow::Result<File> {
    ensure!(
        root.path(CURRENT).exists(),
        "nothing is installed in {}",
        root.base().display()
    );
    lock_claimed(root)
}

pub fn lock_claimed(root: &Root) -> anyhow::Result<File> {
    let lock = open_lock(root, LOCK)?;
    lock.try_lock().context("another command is running")?;
    Ok(lock)
}

pub fn hold_supervisor_lock(root: &Root) -> anyhow::Result<Option<File>> {
    let lock = open_lock(root, SUPERVISOR_LOCK)?;
    let deadline = Instant::now() + PATIENCE;
    while lock.try_lock().is_err() {
        if Instant::now() > deadline {
            return Ok(None);
        }
        std::thread::sleep(PAUSE);
    }
    let mut own = open_lock(root, SUPERVISOR_PROCESS)?;
    own.set_len(0)?;
    write!(own, "{}", std::process::id())?;
    own.sync_all()?;
    Ok(Some(lock))
}

pub fn supervisor(root: &Root) -> anyhow::Result<Option<u32>> {
    if !root.path(SUPERVISOR_LOCK).try_exists()? {
        return Ok(None);
    }
    let lock = open_lock(root, SUPERVISOR_LOCK)?;
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if lock.try_lock_shared().is_ok() {
            return Ok(None);
        }
        let named = std::fs::read_to_string(root.path(SUPERVISOR_PROCESS)).unwrap_or_default();
        if let Ok(id) = named.trim().parse() {
            return Ok(Some(id));
        }
        std::thread::sleep(PAUSE);
    }
    bail!("the lock of the supervisor names no process")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::STATE_DIRECTORY;

    #[test]
    fn only_a_held_lock_names_the_supervisor() {
        let directory = tempfile::tempdir().expect("directory");
        let root = Root::at(directory.path());
        std::fs::create_dir(root.path(STATE_DIRECTORY)).expect("state");
        assert_eq!(supervisor(&root).expect("none"), None);
        let held = hold_supervisor_lock(&root).expect("lock").expect("free");
        assert_eq!(supervisor(&root).expect("held"), Some(std::process::id()));
        assert!(hold_supervisor_lock(&root).expect("second").is_none());
        drop(held);
        assert_eq!(supervisor(&root).expect("free"), None);
    }
}
