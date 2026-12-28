use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use node_release::finding::Finding;
use node_release::root::Root;
use node_release::system::{remove_if_present, replace_file};
use thread_backup::run::{Backup, Outcome, megabytes};
use thread_backup::sessions::Homes;
use thread_backup::state::Built;

use crate::config::NodeConfig;
use crate::launch::private_directory;
use crate::layout::{CONFIG, T3_DATABASE, THREAD_BACKUP, THREAD_BACKUP_SWITCH};

pub mod commands;
mod terminal;

const LOOK: Duration = Duration::from_secs(5 * 60);

fn backup(root: &Root) -> anyhow::Result<Backup> {
    let home = NodeConfig::load(&root.path(CONFIG))?.owner.home;
    let folder = root.path(THREAD_BACKUP);
    private_directory(&folder)?;
    let homes = Homes {
        claude: home.join(".claude"),
        codex: home.join(".codex"),
    };
    Ok(Backup::new(&folder, &root.path(T3_DATABASE), homes))
}

fn now() -> anyhow::Result<i64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(since.as_secs().try_into()?)
}

#[must_use]
pub fn is_on(root: &Root) -> bool {
    root.path(THREAD_BACKUP_SWITCH).exists()
}

fn on(root: &Root) -> anyhow::Result<&'static str> {
    if is_on(root) {
        return Ok("the copies are on already");
    }
    let backup = backup(root)?;
    backup.ready()?;
    backup.begin(now()?)?;
    replace_file(&root.path(THREAD_BACKUP_SWITCH), b"on\n", 0o600, |_| Ok(()))
        .context("cannot switch the copies on")?;
    Ok("the copies are on: one a day while the node runs, the first within minutes")
}

fn off(root: &Root) -> anyhow::Result<&'static str> {
    remove_if_present(&root.path(THREAD_BACKUP_SWITCH)).context("cannot switch the copies off")?;
    Ok("the copies are off; those on the server stay")
}

pub fn keep(root: &Root) -> anyhow::Result<()> {
    loop {
        match attempt(root) {
            Ok(Some(text)) => println!("{text}"),
            Ok(None) => {}
            Err(error) => eprintln!("{error:#}"),
        }
        std::thread::sleep(LOOK);
    }
}

fn attempt(root: &Root) -> anyhow::Result<Option<String>> {
    let backup = backup(root)?;
    let now = now()?;
    if !backup.state()?.is_due(now) {
        return Ok(None);
    }
    backup.now(now).map(|outcome| Some(told(&outcome)))
}

fn told(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Sent(copy) => format!("the server has the copy: {}", described(copy)),
        Outcome::AlreadySent(day) => format!("the server already has the copy of {day}"),
    }
}

fn described(copy: &Built) -> String {
    let Built {
        day,
        bytes,
        threads,
        missing,
        ..
    } = copy;
    let missing = match missing {
        0 => String::new(),
        missing => format!(", {missing} sessions were not found (see `backup plan`)"),
    };
    format!("{day}, {threads} threads, {}{missing}", megabytes(*bytes))
}

fn last_copy(backup: &Backup) -> anyhow::Result<String> {
    Ok(backup.state()?.sent.map_or_else(
        || "nothing sent yet".to_owned(),
        |sent| described(&sent.copy),
    ))
}

fn complaints(root: &Root) -> anyhow::Result<Vec<String>> {
    Ok(backup(root)?.state()?.complaints(now()?))
}

#[must_use]
pub fn summary(root: &Root) -> Vec<String> {
    if !is_on(root) {
        return vec!["backup    off".to_owned()];
    }
    let last = backup(root).and_then(|backup| last_copy(&backup));
    let mut lines = match last {
        Ok(last) => vec![format!("backup    on, {last}")],
        Err(error) => return vec![format!("backup    on, attention: {error:#}")],
    };
    match complaints(root) {
        Ok(complaints) => lines.extend(complaints.iter().map(|text| format!("attention {text}"))),
        Err(error) => lines.push(format!("attention {error:#}")),
    }
    lines
}

#[must_use]
pub fn finding(root: &Root) -> Finding {
    let check = "copies of T3 threads reach the server";
    match complaints(root) {
        Ok(complaints) if complaints.is_empty() => {
            let last = backup(root).and_then(|backup| last_copy(&backup));
            Finding::new(last.is_ok(), check, last.unwrap_or_default())
        }
        Ok(complaints) => Finding::new(false, check, complaints.join("; ")),
        Err(error) => Finding::new(false, check, format!("{error:#}")),
    }
}
