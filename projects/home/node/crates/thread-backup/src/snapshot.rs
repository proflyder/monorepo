use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Context;
use node_release::bundle::archive::Hashing;
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, Project};
use crate::sessions::{Found, Sessions};

const BLOCK: u64 = 64 * 1024;

pub struct Selection {
    pub catalog: Catalog,
    pub files: Vec<Found>,
    pub missing: Vec<String>,
}

impl Selection {
    pub fn new(mut catalog: Catalog, sessions: &Sessions) -> anyhow::Result<Self> {
        let mut files = BTreeMap::new();
        let mut missing = Vec::new();
        for thread in catalog
            .projects
            .iter_mut()
            .flat_map(|project| &mut project.threads)
        {
            for session in &mut thread.sessions {
                let found = sessions.of(session.agent, &session.id)?;
                if found.is_empty() {
                    let agent = session.agent.name();
                    missing.push(format!("thread {}: no {agent} session on disk", thread.id));
                }
                session.files = found.iter().map(|file| file.name.clone()).collect();
                files.extend(found.into_iter().map(|file| (file.name, file.path)));
            }
        }
        Ok(Self {
            catalog,
            files: files
                .into_iter()
                .map(|(name, path)| Found { name, path })
                .collect(),
            missing,
        })
    }

    #[must_use]
    pub fn threads(&self) -> usize {
        count(&self.catalog.projects)
    }
}

#[must_use]
pub fn count(projects: &[Project]) -> usize {
    projects.iter().map(|project| project.threads.len()).sum()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub modified: i64,
}

pub struct Taken {
    pub entry: Entry,
    path: PathBuf,
}

impl Taken {
    pub fn open(&self) -> std::io::Result<impl Read> {
        Ok(File::open(&self.path)?.take(self.entry.size))
    }
}

pub fn take(source: &Found, target: PathBuf) -> anyhow::Result<Option<Taken>> {
    match std::fs::copy(&source.path, &target) {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", source.path.display()));
        }
    }
    let modified = source
        .path
        .metadata()
        .and_then(|metadata| metadata.modified());
    let modified = modified
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    let mut file = File::open(&target)?;
    let size = if source.name.ends_with(".jsonl") {
        whole_lines(&mut file)?
    } else {
        file.metadata()?.len()
    };
    file.seek(SeekFrom::Start(0))?;
    Ok(Some(Taken {
        entry: Entry {
            name: source.name.clone(),
            size,
            sha256: Hashing::new(file.take(size)).finish()?,
            modified: modified.map_or(0, |time| time.as_secs().cast_signed()),
        },
        path: target,
    }))
}

fn whole_lines(file: &mut File) -> std::io::Result<u64> {
    let length = file.metadata()?.len();
    let mut end = length;
    while end > 0 {
        let start = end.saturating_sub(BLOCK);
        let mut block = Vec::new();
        file.seek(SeekFrom::Start(start))?;
        file.by_ref().take(end - start).read_to_end(&mut block)?;
        if let Some(at) = block.iter().rposition(|&byte| byte == b'\n') {
            return Ok(start + at as u64 + 1);
        }
        end = start;
    }
    Ok(length)
}

pub fn take_all(files: &[Found], work: &Path) -> anyhow::Result<(Vec<Taken>, Vec<String>)> {
    let mut taken = Vec::new();
    let mut missing = Vec::new();
    for (index, file) in files.iter().enumerate() {
        match take(file, work.join(index.to_string()))? {
            Some(file) => taken.push(file),
            None => missing.push(format!("{} went away", file.name)),
        }
    }
    Ok((taken, missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(name: &str, text: &str) -> String {
        let directory = tempfile::tempdir().expect("directory");
        let source = Found {
            name: name.to_owned(),
            path: directory.path().join("source"),
        };
        std::fs::write(&source.path, text).expect("write");
        let taken = take(&source, directory.path().join("copy"))
            .expect("take")
            .expect("there");
        std::fs::write(&source.path, "rewritten later").expect("rewrite");
        let mut content = String::new();
        taken
            .open()
            .expect("open")
            .read_to_string(&mut content)
            .expect("read");
        assert_eq!(content.len() as u64, taken.entry.size);
        let digest = Hashing::new(content.as_bytes()).finish().expect("digest");
        assert_eq!(taken.entry.sha256, digest);
        content
    }

    #[test]
    fn a_line_that_is_being_written_is_left_out() {
        assert_eq!(taken("a.jsonl", "{\"a\":1}\n{\"b\":"), "{\"a\":1}\n");
        assert_eq!(taken("a.jsonl", "{\"a\":1}\n"), "{\"a\":1}\n");
        assert_eq!(taken("a.jsonl", "{\"a\":1}"), "{\"a\":1}");
        assert_eq!(taken("a.jsonl", ""), "");
        let long = "x".repeat(200_000);
        assert_eq!(taken("a.jsonl", &format!("one\n{long}")), "one\n");
        assert_eq!(taken("a.txt", "one\ntwo"), "one\ntwo");
    }

    #[test]
    fn a_file_that_went_away_does_not_stop_the_copy() {
        let directory = tempfile::tempdir().expect("directory");
        let lost = Found {
            name: "claude/projects/a/b.jsonl".to_owned(),
            path: directory.path().join("lost"),
        };
        let (taken, missing) = take_all(&[lost], directory.path()).expect("take");
        assert!(taken.is_empty());
        assert_eq!(missing, ["claude/projects/a/b.jsonl went away"]);
    }
}
