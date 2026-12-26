use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::Context;
use node_release::agent::Agent;
use node_release::system::complete;

use crate::environment::{of_an_agent, search_path};
use crate::process::clean;
use crate::system::discovery::{file_names, interpreter};

pub use crate::system::discovery::{folders, is_program};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub agents: BTreeMap<Agent, PathBuf>,
    pub path: Vec<PathBuf>,
}

pub fn find(folders: &[PathBuf], given: BTreeMap<Agent, PathBuf>) -> anyhow::Result<Found> {
    let mut found = Found {
        agents: given,
        path: Vec::new(),
    };
    for agent in Agent::ALL {
        if let std::collections::btree_map::Entry::Vacant(place) = found.agents.entry(agent)
            && let Some(program) = lookup(folders, agent.name())
        {
            place.insert(program);
        }
    }
    for program in found.agents.values() {
        let interpreter = interpreter(program)?.and_then(|name| lookup(folders, &name));
        for path in [Some(program.clone()), interpreter].into_iter().flatten() {
            let folder = path.parent().context("a program has no folder")?.to_owned();
            if !found.path.contains(&folder) {
                found.path.push(folder);
            }
        }
    }
    Ok(found)
}

fn lookup(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    folders
        .iter()
        .flat_map(|folder| file_names(name).map(|name| folder.join(name)))
        .find(|path| is_program(path))
}

pub fn version(program: &Path, home: &Path, path: &[PathBuf]) -> anyhow::Result<String> {
    let text = complete(
        clean(program, &["--version"])
            .envs(of_an_agent(home))
            .env("PATH", search_path(path))
            .stdin(Stdio::null()),
    )?;
    Ok(text.lines().next().unwrap_or_default().trim().to_owned())
}
