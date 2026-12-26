use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, ensure};
use node_release::root::Root;
use node_release::system::{CommandError, System, complete};
use tokio::io::AsyncReadExt as _;
use windows_owner::launch::{LaunchError, outside_of_the_terminal};
use windows_owner::process::{end, is_elevated, own_sid, running};

use super::channel::connect;
use super::environment::{KEPT, neutral_folder, system_path};
use super::layout::SUPERVISOR_CHANNEL;
use super::supervision::KEPT_BY_TERMINAL;
use crate::process::{Process, is_agent, wait};
use crate::record::Record;

const LISTED: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default)]
pub struct Local;

#[must_use]
pub fn clean(program: impl AsRef<Path>, arguments: &[&str]) -> Command {
    let mut command = Command::new(program.as_ref());
    command
        .args(arguments)
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|name| Some((name, std::env::var_os(name)?))),
        )
        .env("PATH", system_path())
        .current_dir(neutral_folder());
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

pub fn find(id: u32) -> anyhow::Result<Option<Process>> {
    Ok(running(id)?.map(|found| Process {
        id,
        started: found.started.to_string(),
    }))
}

pub fn agents(root: &Root) -> anyhow::Result<usize> {
    let asked = Instant::now();
    loop {
        let agents = listed_agents(&Record::load(root)?)?;
        if agents > 0 || asked.elapsed() > LISTED {
            return Ok(agents);
        }
        std::thread::sleep(POLL);
    }
}

fn listed_agents(record: &Record) -> anyhow::Result<usize> {
    let mut agents = 0;
    for process in &record.family {
        let found = running(process.id)?;
        agents += usize::from(found.is_some_and(|found| {
            found.started.to_string() == process.started && is_agent(Path::new(&found.image_path))
        }));
    }
    Ok(agents)
}

pub fn refuse_administrator() -> anyhow::Result<()> {
    ensure!(
        !is_elevated()?,
        "run this in an ordinary window, not as administrator"
    );
    Ok(())
}

pub async fn end_leftovers(_: &Root, family: Vec<Process>) -> anyhow::Result<()> {
    for process in family {
        end_one(&process)?;
    }
    Ok(())
}

fn end_one(process: &Process) -> anyhow::Result<()> {
    let started = process
        .started
        .parse()
        .context("the process list is damaged")?;
    end(process.id, started).with_context(|| format!("process {} does not end", process.id))
}

pub fn ask_to_end(root: &Root, _: u32) -> anyhow::Result<()> {
    wait(async {
        let mut stream = connect(&root.path(SUPERVISOR_CHANNEL)).await?;
        let _closed = stream.read_to_end(&mut Vec::new()).await;
        Ok(())
    })
}

pub fn force_to_end(record: &Record, supervisor: u32) -> anyhow::Result<()> {
    let named = record.supervisor.as_ref();
    let process = named
        .filter(|process| process.id == supervisor)
        .with_context(|| format!("process {supervisor} is not in the process list"))?;
    end_one(process)
}

pub fn start_supervisor(command: &mut Command) -> anyhow::Result<Child> {
    outside_of_the_terminal(command).map_err(|error| match error {
        LaunchError::KeptByTerminal => anyhow::anyhow!(KEPT_BY_TERMINAL),
        LaunchError::Failed(error) => {
            anyhow::Error::new(error).context("cannot start the supervisor")
        }
    })
}

pub fn hand_over(command: &mut Command) -> anyhow::Result<bool> {
    let status = command.status().context("cannot start the program")?;
    Ok(status.success())
}

pub fn own_account() -> anyhow::Result<String> {
    Ok(own_sid()?.to_string())
}

pub fn owner_name() -> anyhow::Result<String> {
    std::env::var("USERNAME").context("the name of the account is not known")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_gets_no_other_variable_of_the_caller() {
        let mut command = clean("cmd", &["/d", "/c", "set"]);
        let text = complete(command.stdin(Stdio::null())).expect("set");
        for line in text.lines() {
            let (name, _) = line.split_once('=').expect("variable");
            let known = KEPT.iter().chain(&["PATH", "PROMPT"]);
            assert!(
                known
                    .into_iter()
                    .any(|kept| kept.eq_ignore_ascii_case(name)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_number_that_another_process_got_is_not_ours() {
        let own = find(std::process::id()).expect("find").expect("process");
        let earlier = Process {
            id: own.id,
            started: "1".to_owned(),
        };
        end_one(&earlier).expect("left alone");
        let record = Record {
            supervisor: Some(earlier),
            ..Record::default()
        };
        assert!(force_to_end(&record, own.id + 4).is_err());
        assert!(force_to_end(&Record::default(), own.id).is_err());
    }
}
