use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::Context;
use node_release::agent::Agent;
use node_release::system::complete;

use crate::environment::search_path;
use crate::host::clean;

const HOME_FOLDERS: &[&str] = &[".local/bin", ".claude/local"];
const SHARED_FOLDERS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];
const TEMPORARY: &[&str] = &["/tmp", "/private", "/var"];
const LONGEST_FIRST_LINE: usize = 256;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub agents: BTreeMap<Agent, PathBuf>,
    pub path: Vec<PathBuf>,
}

#[must_use]
pub fn folders(home: &Path, caller: Option<&str>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = HOME_FOLDERS
        .iter()
        .map(|folder| home.join(folder))
        .chain(SHARED_FOLDERS.iter().map(PathBuf::from))
        .collect();
    for folder in caller.unwrap_or_default().split(':').map(PathBuf::from) {
        let lasting = folder.is_absolute()
            && !TEMPORARY
                .iter()
                .any(|temporary| folder.starts_with(temporary));
        if lasting && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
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
        .map(|folder| folder.join(name))
        .find(|path| is_program(path))
}

#[must_use]
pub fn is_program(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn interpreter(program: &Path) -> anyhow::Result<Option<String>> {
    let file = std::fs::File::open(program)
        .with_context(|| format!("cannot open {}", program.display()))?;
    let mut line = Vec::new();
    std::io::Read::take(BufReader::new(file), LONGEST_FIRST_LINE as u64)
        .read_until(b'\n', &mut line)?;
    let Ok(line) = String::from_utf8(line) else {
        return Ok(None);
    };
    Ok(line
        .strip_prefix("#!/usr/bin/env ")
        .and_then(|rest| rest.split_whitespace().find(|word| !word.starts_with('-')))
        .map(str::to_owned))
}

pub fn version(program: &Path, home: &Path, path: &[PathBuf]) -> anyhow::Result<String> {
    let name = program.to_str().context("the path is not text")?;
    let text = complete(
        clean(name, &["--version"])
            .env("HOME", home)
            .env("PATH", search_path(path))
            .stdin(Stdio::null()),
    )?;
    Ok(text.lines().next().unwrap_or_default().trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create");
        std::fs::write(path, text).expect("write");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }

    #[test]
    fn only_programs_that_are_there_are_listed_with_their_interpreter() {
        let directory = tempfile::tempdir().expect("directory");
        let (first, second) = (directory.path().join("a"), directory.path().join("b"));
        program(
            &first.join("codex"),
            "#!/usr/bin/env -S node --no-warnings\n",
        );
        program(&second.join("codex"), "#!/bin/sh\n");
        program(&second.join("node"), "#!/bin/sh\n");
        std::fs::write(first.join("claude"), "not executable").expect("write");
        let folders = [first.clone(), second.clone()];
        let found = find(&folders, BTreeMap::new()).expect("find");
        assert_eq!(
            found,
            Found {
                agents: BTreeMap::from([(Agent::Codex, first.join("codex"))]),
                path: vec![first, second],
            }
        );
    }

    #[test]
    fn a_program_named_by_the_owner_wins() {
        let directory = tempfile::tempdir().expect("directory");
        let (own, other) = (
            directory.path().join("own/claude"),
            directory.path().join("a"),
        );
        program(&own, "#!/bin/sh\necho 1.2.3\necho \"$HOME $SECRET\"\n");
        program(&other.join("claude"), "#!/bin/sh\n");
        let given = BTreeMap::from([(Agent::Claude, own.clone())]);
        let found = find(&[other], given).expect("find");
        assert_eq!(found.agents[&Agent::Claude], own);
        let version = version(&own, directory.path(), &found.path).expect("version");
        assert_eq!(version, "1.2.3");
    }

    #[test]
    fn folders_of_a_terminal_session_are_not_taken() {
        let caller = "/var/folders/x/bin:relative:/opt/tools/bin:/opt/homebrew/bin:/tmp/y";
        assert_eq!(
            folders(Path::new("/Users/owner"), Some(caller)),
            [
                "/Users/owner/.local/bin",
                "/Users/owner/.claude/local",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/opt/tools/bin",
            ]
            .map(PathBuf::from)
        );
    }
}
