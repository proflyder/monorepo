use std::collections::BTreeMap;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::Context;
use node_release::root::Root;
use node_release::system::{CommandError, System, complete};
use rustix::process::{Pid, Signal, kill_process};
use tokio::time::{Instant, sleep};

use super::environment::{SYSTEM_PATH, marker};
use crate::launch::Part;
use crate::process::{Process, is_agent};
use crate::record::Record;

const PS: &str = "/bin/ps";
const COLUMNS: &str = "pid=,ppid=,stat=,lstart=,comm=";
const START_WORDS: usize = 5;
const POLITE: Duration = Duration::from_secs(10);
const FORCED: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default)]
pub struct Local;

#[must_use]
pub fn clean(program: impl AsRef<Path>, arguments: &[&str]) -> Command {
    let mut command = Command::new(program.as_ref());
    command
        .args(arguments)
        .env_clear()
        .env("PATH", SYSTEM_PATH)
        .current_dir("/");
    command
}

impl System for Local {
    fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError> {
        complete(clean(program, arguments).stdin(Stdio::null()))
    }

    fn own(&self, _: &Path, _: u32, _: u32) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub process: Process,
    pub parent: u32,
    pub program: String,
}

pub fn table() -> anyhow::Result<Vec<Row>> {
    let text = complete(
        clean(PS, &["-axo", COLUMNS])
            .env("TZ", "UTC0")
            .stdin(Stdio::null()),
    )
    .context("cannot list the processes")?;
    Ok(text.lines().filter_map(row).collect())
}

fn row(line: &str) -> Option<Row> {
    let mut words = line.split_whitespace();
    let id = words.next()?.parse().ok()?;
    let parent = words.next()?.parse().ok()?;
    if words.next()?.starts_with('Z') {
        return None;
    }
    let started: Vec<_> = words.by_ref().take(START_WORDS).collect();
    Some(Row {
        process: Process {
            id,
            started: started.join(" "),
        },
        parent,
        program: words.collect::<Vec<_>>().join(" "),
    })
}

pub fn heirs(variable: &str) -> anyhow::Result<Vec<Process>> {
    let list = |options: &str| {
        complete(clean(PS, &[options, "-o", "pid=,command="]).stdin(Stdio::null()))
            .context("cannot list the processes")
    };
    let with_variables = list("-axwwE")?;
    let plain = list("-axww")?;
    let plain: BTreeMap<_, _> = plain.lines().filter_map(command).collect();
    let marked: Vec<u32> = with_variables
        .lines()
        .filter_map(command)
        .filter(|(id, text)| {
            let variables = plain.get(id).and_then(|plain| text.strip_prefix(plain));
            *id != std::process::id() && variables.is_some_and(|text| holds(text, variable))
        })
        .map(|(id, _)| id)
        .collect();
    let rows = table()?.into_iter().map(|row| row.process);
    Ok(rows.filter(|row| marked.contains(&row.id)).collect())
}

fn command(line: &str) -> Option<(u32, &str)> {
    let (id, text) = line.trim_start().split_once(' ')?;
    Some((id.parse().ok()?, text.trim_end()))
}

fn holds(variables: &str, wanted: &str) -> bool {
    format!("{variables} ").contains(&format!(" {wanted} "))
}

pub fn find(id: u32) -> anyhow::Result<Option<Process>> {
    Ok(table()?
        .into_iter()
        .map(|row| row.process)
        .find(|process| process.id == id))
}

pub fn signal(id: u32, signal: Signal) {
    let id = i32::try_from(id).ok().and_then(Pid::from_raw);
    if let Some(id) = id {
        let _already_gone = kill_process(id, signal);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Family(BTreeMap<u32, String>);

impl Family {
    #[must_use]
    pub fn of(processes: impl IntoIterator<Item = Process>) -> Self {
        Self(
            processes
                .into_iter()
                .map(|process| (process.id, process.started))
                .collect(),
        )
    }

    #[must_use]
    pub fn members(&self) -> Vec<Process> {
        self.0
            .iter()
            .map(|(&id, started)| Process {
                id,
                started: started.clone(),
            })
            .collect()
    }

    #[must_use]
    pub fn with(mut self, others: Vec<Process>) -> Self {
        self.0.extend(Self::of(others).0);
        self
    }

    pub fn refresh(&mut self, table: &[Row]) {
        self.0.retain(|id, started| {
            table
                .iter()
                .any(|row| row.process.id == *id && row.process.started == *started)
        });
        let mut grown = true;
        while grown {
            let before = self.0.len();
            for row in table {
                if self.0.contains_key(&row.parent) {
                    self.0
                        .entry(row.process.id)
                        .or_insert_with(|| row.process.started.clone());
                }
            }
            grown = self.0.len() > before;
        }
    }

    pub async fn end(self) -> anyhow::Result<()> {
        self.end_within(POLITE).await
    }

    async fn end_within(mut self, polite: Duration) -> anyhow::Result<()> {
        for (kind, limit) in [(Signal::TERM, polite), (Signal::KILL, FORCED)] {
            let deadline = Instant::now() + limit;
            let mut told = Self::default();
            loop {
                self.refresh(&table()?);
                if self.0.is_empty() {
                    return Ok(());
                }
                for (&id, started) in &self.0 {
                    if told.0.insert(id, started.clone()).as_ref() != Some(started) {
                        signal(id, kind);
                    }
                }
                if Instant::now() > deadline {
                    break;
                }
                sleep(POLL).await;
            }
        }
        anyhow::bail!("processes {:?} do not end", self.0.keys())
    }
}

pub fn agents(root: &Root) -> anyhow::Result<usize> {
    let record = Record::load(root)?;
    let t3 = record
        .parts
        .get(&Part::T3)
        .and_then(|part| part.process.as_ref());
    Ok(match t3 {
        Some(t3) => agents_below(&table()?, t3),
        None => 0,
    })
}

pub fn refuse_administrator() -> anyhow::Result<()> {
    anyhow::ensure!(
        !rustix::process::geteuid().is_root(),
        "run this without sudo"
    );
    Ok(())
}

pub async fn end_leftovers(root: &Root, family: Vec<Process>) -> anyhow::Result<()> {
    Family::of(family).with(heirs(&marker(root))?).end().await
}

pub fn ask_to_end(_: &Root, supervisor: u32) -> anyhow::Result<()> {
    signal(supervisor, Signal::TERM);
    Ok(())
}

pub fn force_to_end(_: &Record, supervisor: u32) -> anyhow::Result<()> {
    signal(supervisor, Signal::KILL);
    Ok(())
}

pub fn start_supervisor(command: &mut Command) -> anyhow::Result<Child> {
    command.spawn().context("cannot start the supervisor")
}

pub fn hand_over(command: &mut Command) -> anyhow::Result<bool> {
    Err(command.exec()).context("cannot start the program")
}

pub fn own_account() -> anyhow::Result<String> {
    Ok(rustix::process::geteuid().as_raw().to_string())
}

pub fn owner_name() -> anyhow::Result<String> {
    Ok(Local.run("/usr/bin/id", &["-un"])?.trim().to_owned())
}

#[must_use]
fn agents_below(table: &[Row], ancestor: &Process) -> usize {
    let mut family = Family::of([ancestor.clone()]);
    family.refresh(table);
    table
        .iter()
        .filter(|row| family.0.contains_key(&row.process.id) && is_agent(Path::new(&row.program)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Row> {
        text.lines().filter_map(row).collect()
    }

    const TABLE: &str = "
        1     0 Ss   Mon Jan  1 10:00:00 2026 /sbin/launchd
       10     1 S    Mon Jan  1 10:00:01 2026 /a b/t3
       11    10 S    Mon Jan  1 10:00:02 2026 node
       12    11 Ss+  Mon Jan  1 10:00:03 2026 /opt/bin/claude
       13    10 Z    Mon Jan  1 10:00:03 2026 codex
       20     1 S    Mon Jan  1 10:00:04 2026 /usr/bin/codex";

    fn t3() -> Process {
        Process {
            id: 10,
            started: "Mon Jan 1 10:00:01 2026".to_owned(),
        }
    }

    #[test]
    fn a_family_is_found_by_parents_and_not_by_names() {
        let table = rows(TABLE);
        assert_eq!(table[1].program, "/a b/t3");
        assert_eq!(agents_below(&table, &t3()), 1);
        let mut family = Family::of([t3()]);
        family.refresh(&table);
        let ids: Vec<_> = family.0.keys().copied().collect();
        assert_eq!(ids, [10, 11, 12]);
    }

    #[test]
    fn a_number_that_another_process_got_is_not_ours() {
        let mut family = Family::of([Process {
            id: 10,
            started: "Mon Jan 1 09:00:00 2026".to_owned(),
        }]);
        family.refresh(&rows(TABLE));
        assert!(family.0.is_empty());
    }

    #[test]
    fn a_child_stays_known_after_its_parent_is_gone() {
        let mut family = Family::of([t3()]);
        family.refresh(&rows(TABLE));
        let orphan = "12 1 Ss Mon Jan 1 10:00:03 2026 /opt/bin/claude";
        family.refresh(&rows(orphan));
        assert_eq!(family.members().len(), 1);
    }

    #[test]
    fn a_variable_counts_only_as_a_whole() {
        assert!(holds(" A=1 HUB=/a b", "HUB=/a"));
        assert!(holds(" HUB=/a", "HUB=/a"));
        assert!(!holds(" HUB=/ab", "HUB=/a"));
        assert!(!holds(" OLDHUB=/a", "HUB=/a"));
    }

    #[tokio::test]
    async fn the_end_reaches_a_stubborn_grandchild() {
        let mut shell = clean(
            "/bin/sh",
            &[
                "-c",
                "/bin/sh -c 'trap \"\" TERM; while :; do sleep 1; done' & wait",
            ],
        )
        .stdin(Stdio::null())
        .spawn()
        .expect("shell");
        let own = find(shell.id()).expect("table").expect("the shell");
        let mut family = Family::of([own]);
        while family.members().len() < 2 {
            family.refresh(&table().expect("table"));
        }
        family
            .clone()
            .end_within(Duration::from_millis(500))
            .await
            .expect("end");
        shell.wait().expect("reaped");
        family.refresh(&table().expect("table"));
        assert!(family.members().is_empty());
    }

    #[test]
    fn a_command_gets_no_variable_of_the_caller() {
        let text = Local.run("/usr/bin/env", &[]).expect("env");
        assert_eq!(text, format!("PATH={SYSTEM_PATH}\n"));
    }
}
