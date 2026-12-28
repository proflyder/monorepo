use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, ensure};
use rusqlite::{Connection, OpenFlags, Transaction};
use serde::{Deserialize, Serialize};

const PATIENCE: Duration = Duration::from_secs(10);

const PROJECTS: &str = "SELECT project_id, title, workspace_root FROM projection_projects
     WHERE deleted_at IS NULL ORDER BY project_id";
const THREADS: &str = "SELECT thread_id, title, archived_at IS NOT NULL,
            json_extract(payload_json, '$.worktreePath'), json_extract(payload_json, '$.branch')
     FROM orchestration_v2_projection_threads
     WHERE project_id = ?1 AND deleted_at IS NULL ORDER BY created_at, thread_id";
const SESSIONS: &str =
    "SELECT DISTINCT driver, json_extract(payload_json, '$.nativeThreadRef.nativeId')
     FROM orchestration_v2_projection_provider_threads
     WHERE thread_id = ?1 ORDER BY 1, 2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    fn of_driver(driver: &str) -> Option<Self> {
        match driver {
            "claudeAgent" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub agent: Agent,
    pub id: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub archived: bool,
    pub worktree: Option<PathBuf>,
    pub branch: Option<String>,
    pub sessions: Vec<Session>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub title: String,
    pub folder: PathBuf,
    pub threads: Vec<Thread>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub projects: Vec<Project>,
    pub others: Vec<PathBuf>,
    pub gone: Vec<PathBuf>,
    pub skipped: Vec<String>,
}

pub fn read(database: &Path, wanted: &[PathBuf]) -> anyhow::Result<Catalog> {
    ensure!(
        database.is_file(),
        "T3 has no database at {}",
        database.display()
    );
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut connection =
        Connection::open_with_flags(database, flags).context("cannot open the database of T3")?;
    connection.busy_timeout(PATIENCE)?;
    let snapshot = connection.transaction()?;
    select(&snapshot, wanted).context(
        "the database of T3 looks different than expected: this version of the node cannot copy it",
    )
}

fn select(snapshot: &Transaction<'_>, wanted: &[PathBuf]) -> anyhow::Result<Catalog> {
    let mut catalog = Catalog::default();
    let mut found = Vec::new();
    let mut statement = snapshot.prepare(PROJECTS)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let folder = PathBuf::from(row.get::<_, String>(2)?);
        if !wanted.iter().any(|path| same(path, &folder)) {
            catalog.others.push(folder);
            continue;
        }
        let id: String = row.get(0)?;
        catalog.projects.push(Project {
            title: row.get(1)?,
            threads: threads(snapshot, &id, &mut catalog.skipped)?,
            folder: folder.clone(),
        });
        found.push(folder);
    }
    let is_gone = |path: &&PathBuf| !found.iter().any(|folder| same(path, folder));
    catalog.gone = wanted.iter().filter(is_gone).cloned().collect();
    Ok(catalog)
}

fn same(left: &Path, right: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    left == right || real(left) == real(right)
}

fn threads(
    snapshot: &Transaction<'_>,
    project: &str,
    skipped: &mut Vec<String>,
) -> anyhow::Result<Vec<Thread>> {
    let mut threads = Vec::new();
    let mut statement = snapshot.prepare_cached(THREADS)?;
    let mut rows = statement.query([project])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        threads.push(Thread {
            title: row.get(1)?,
            archived: row.get(2)?,
            worktree: row.get::<_, Option<String>>(3)?.map(PathBuf::from),
            branch: row.get(4)?,
            sessions: sessions(snapshot, &id, skipped)?,
            id,
        });
    }
    Ok(threads)
}

fn sessions(
    snapshot: &Transaction<'_>,
    thread: &str,
    skipped: &mut Vec<String>,
) -> anyhow::Result<Vec<Session>> {
    let mut sessions = Vec::new();
    let mut statement = snapshot.prepare_cached(SESSIONS)?;
    let mut rows = statement.query([thread])?;
    while let Some(row) = rows.next()? {
        let driver: Option<String> = row.get(0)?;
        let Some(id) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        let driver = driver.unwrap_or_default();
        match Agent::of_driver(&driver) {
            Some(agent) => sessions.push(Session {
                agent,
                id,
                files: Vec::new(),
            }),
            None => skipped.push(format!(
                "thread {thread}: sessions of {driver} are not copied"
            )),
        }
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Mac;

    #[test]
    fn only_named_projects_and_threads_that_still_exist_are_listed() {
        let mac = Mac::new();
        let app = mac.project("app");
        let other = mac.project("other");
        mac.thread(
            "app",
            "kept",
            "Kept",
            &[("claudeAgent", "s1"), ("codex", "s2")],
        );
        mac.thread("app", "gone", "Gone", &[("claudeAgent", "s3")]);
        mac.thread("other", "private", "Private", &[("claudeAgent", "s4")]);
        mac.sql("UPDATE orchestration_v2_projection_threads SET deleted_at = 'x' WHERE thread_id = 'gone'");
        mac.thread("app", "pi", "Pi", &[("pi", "s5")]);
        let lost = mac.path("lost");
        let catalog = read(&mac.database(), &[app.clone(), lost.clone()]).expect("read");
        assert_eq!(catalog.projects.len(), 1);
        assert_eq!(catalog.projects[0].folder, app);
        let threads = &catalog.projects[0].threads;
        let titles: Vec<_> = threads.iter().map(|thread| thread.title.as_str()).collect();
        assert_eq!(titles, ["Kept", "Pi"]);
        assert_eq!(threads[0].sessions.len(), 2);
        assert_eq!((catalog.others, catalog.gone), (vec![other], vec![lost]));
        assert_eq!(catalog.skipped.len(), 1);
    }

    #[test]
    fn a_database_in_use_is_read_and_not_changed() {
        let mac = Mac::new();
        let app = mac.project("app");
        mac.thread("app", "one", "One", &[]);
        let writer = mac.connection();
        writer
            .execute_batch("BEGIN IMMEDIATE; UPDATE projection_projects SET title = 'changed'")
            .expect("write");
        let catalog = read(&mac.database(), &[app]).expect("read");
        assert_eq!(catalog.projects[0].title, "app");
    }

    #[test]
    fn an_unknown_schema_is_an_error_and_not_an_empty_copy() {
        let mac = Mac::new();
        let app = mac.project("app");
        mac.sql("ALTER TABLE orchestration_v2_projection_threads RENAME TO threads_v3");
        let error = read(&mac.database(), std::slice::from_ref(&app)).expect_err("unknown");
        assert!(error.to_string().contains("looks different"), "{error:#}");
        assert!(read(&mac.path("missing"), &[app]).is_err());
    }
}
