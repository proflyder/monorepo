use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead as _, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::Value;

use crate::catalog::Agent;

const LONGEST_FIRST_LINE: u64 = 16 * 1024 * 1024;
const DEEPEST: usize = 16;
const COMPRESSED: &str = ".jsonl.zst";

#[derive(Clone, Debug)]
pub struct Homes {
    pub claude: PathBuf,
    pub codex: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
}

pub struct Sessions {
    claude_projects: Vec<Found>,
    rollouts: Vec<Found>,
}

impl Sessions {
    pub fn index(homes: &Homes) -> anyhow::Result<Self> {
        let mut rollouts = Vec::new();
        for folder in ["sessions", "archived_sessions"] {
            let name = format!("codex/{folder}");
            files(&homes.codex.join(folder), &name, DEEPEST, &mut rollouts)?;
        }
        Ok(Self {
            claude_projects: entries(&homes.claude.join("projects"))?
                .into_iter()
                .filter(|(_, path)| path.is_dir())
                .map(|(name, path)| Found {
                    name: format!("claude/projects/{name}"),
                    path,
                })
                .collect(),
            rollouts,
        })
    }

    pub fn of(&self, agent: Agent, id: &str) -> anyhow::Result<Vec<Found>> {
        if !is_plain(id) {
            return Ok(Vec::new());
        }
        match agent {
            Agent::Claude => self.of_claude(id),
            Agent::Codex => Ok(self.of_codex(id)),
        }
    }

    fn of_claude(&self, id: &str) -> anyhow::Result<Vec<Found>> {
        let mut found = Vec::new();
        for project in &self.claude_projects {
            let transcript = project.path.join(format!("{id}.jsonl"));
            if !is_file(&transcript) {
                continue;
            }
            found.push(Found {
                name: format!("{}/{id}.jsonl", project.name),
                path: transcript,
            });
            let name = format!("{}/{id}", project.name);
            files(&project.path.join(id), &name, DEEPEST, &mut found)?;
        }
        Ok(found)
    }

    fn of_codex(&self, id: &str) -> Vec<Found> {
        let mut found = BTreeSet::new();
        let mut wanted = vec![id.to_owned()];
        while let Some(id) = wanted.pop() {
            for rollout in self.rollouts.iter().filter(|rollout| names(rollout, &id)) {
                if found.insert(rollout.clone()) {
                    wanted.extend(base_of(&rollout.path).filter(|base| is_plain(base)));
                }
            }
        }
        found.into_iter().collect()
    }
}

fn is_plain(id: &str) -> bool {
    id.len() >= 2
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn names(rollout: &Found, id: &str) -> bool {
    let Some(name) = rollout.path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let stem = name
        .strip_suffix(COMPRESSED)
        .or_else(|| name.strip_suffix(".jsonl"));
    stem.and_then(|stem| stem.strip_suffix(id))
        .is_some_and(|rest| rest.starts_with("rollout-") && rest.ends_with('-'))
}

fn base_of(rollout: &Path) -> Option<String> {
    let file = File::open(rollout).ok()?;
    let reader: Box<dyn Read> = if rollout.to_string_lossy().ends_with(COMPRESSED) {
        Box::new(zstd::stream::read::Decoder::new(file).ok()?)
    } else {
        Box::new(file)
    };
    let mut first = Vec::new();
    BufReader::new(reader)
        .take(LONGEST_FIRST_LINE)
        .read_until(b'\n', &mut first)
        .ok()?;
    let record: Value = serde_json::from_slice(&first).ok()?;
    let base = record.pointer("/payload/history_base/thread_id")?;
    base.as_str().map(str::to_owned)
}

fn is_file(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
}

fn entries(folder: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot list {}", folder.display()));
        }
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string() {
            found.push((name, entry.path()));
        }
    }
    found.sort();
    Ok(found)
}

fn files(folder: &Path, name: &str, depth: usize, found: &mut Vec<Found>) -> anyhow::Result<()> {
    if depth == 0 || folder.is_symlink() {
        return Ok(());
    }
    for (entry, path) in entries(folder)? {
        let name = format!("{name}/{entry}");
        if is_file(&path) {
            found.push(Found { name, path });
        } else if path.is_dir() {
            files(&path, &name, depth - 1, found)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Mac;

    fn named(mac: &Mac, agent: Agent, id: &str) -> Vec<String> {
        let sessions = Sessions::index(&mac.homes()).expect("index");
        let found = sessions.of(agent, id).expect("find");
        found.into_iter().map(|found| found.name).collect()
    }

    #[test]
    fn a_claude_session_has_a_transcript_and_a_folder_and_nothing_of_its_neighbours() {
        let mac = Mac::new();
        for file in [
            "claude/projects/-app/aa-1.jsonl",
            "claude/projects/-app/aa-1/subagents/one.jsonl",
            "claude/projects/-app/aa-1/tool-results/two.txt",
            "claude/projects/-app/aa-2.jsonl",
            "claude/projects/-app/memory/MEMORY.md",
            "claude/settings.json",
            "claude/projects/-other/aa-1.jsonl",
        ] {
            mac.write(file, "text\n");
        }
        assert_eq!(
            named(&mac, Agent::Claude, "aa-1"),
            [
                "claude/projects/-app/aa-1.jsonl",
                "claude/projects/-app/aa-1/subagents/one.jsonl",
                "claude/projects/-app/aa-1/tool-results/two.txt",
                "claude/projects/-other/aa-1.jsonl",
            ]
        );
        for id in ["../settings", "", ".", "memory/MEMORY"] {
            assert!(named(&mac, Agent::Claude, id).is_empty(), "{id}");
        }
    }

    #[test]
    fn a_rewound_codex_thread_brings_the_rollouts_it_continues() {
        let mac = Mac::new();
        let base = r#"{"type":"session_meta","payload":{"history_base":{"thread_id":"bb-1","end_byte_offset":5}}}"#;
        mac.write(
            "codex/sessions/2026/03/01/rollout-2026-bb-3.jsonl",
            format!("{base}\n"),
        );
        let middle = base.replace("bb-1", "bb-0");
        let middle = zstd::encode_all(format!("{middle}\nmore").as_bytes(), 1).expect("compress");
        mac.write(
            "codex/sessions/2026/02/01/rollout-2026-bb-1.jsonl.zst",
            middle,
        );
        let looped = base.replace("bb-1", "bb-3");
        mac.write(
            "codex/archived_sessions/rollout-2026-bb-0.jsonl",
            format!("{looped}\n"),
        );
        mac.write("codex/sessions/2026/02/01/rollout-2026-bb-9.jsonl", "{}\n");
        mac.write("codex/auth.json", "secret");
        assert_eq!(
            named(&mac, Agent::Codex, "bb-3"),
            [
                "codex/archived_sessions/rollout-2026-bb-0.jsonl",
                "codex/sessions/2026/02/01/rollout-2026-bb-1.jsonl.zst",
                "codex/sessions/2026/03/01/rollout-2026-bb-3.jsonl",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let mac = Mac::new();
        mac.write("secret/key", "secret");
        mac.write("claude/projects/-app/aa-1.jsonl", "text\n");
        std::os::unix::fs::symlink(mac.path("secret"), mac.path("claude/projects/-app/aa-1"))
            .expect("link");
        std::os::unix::fs::symlink(
            mac.path("secret/key"),
            mac.path("claude/projects/-app/aa-2.jsonl"),
        )
        .expect("link");
        assert_eq!(named(&mac, Agent::Claude, "aa-1").len(), 1);
        assert!(named(&mac, Agent::Claude, "aa-2").is_empty());
    }
}
