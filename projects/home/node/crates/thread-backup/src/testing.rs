use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;

use crate::run::Backup;
use crate::sessions::Homes;

const SCHEMA: &str = "PRAGMA journal_mode = WAL;
CREATE TABLE projection_projects (project_id TEXT PRIMARY KEY, title TEXT NOT NULL,
    workspace_root TEXT NOT NULL, deleted_at TEXT);
CREATE TABLE orchestration_v2_projection_threads (thread_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL, title TEXT NOT NULL, created_at TEXT NOT NULL,
    archived_at TEXT, deleted_at TEXT, payload_json TEXT NOT NULL);
CREATE TABLE orchestration_v2_projection_provider_threads (
    provider_thread_id TEXT PRIMARY KEY, thread_id TEXT, driver TEXT, payload_json TEXT NOT NULL);
CREATE TABLE auth_sessions (secret TEXT);
INSERT INTO auth_sessions VALUES ('never-copy-this');";

pub struct Mac {
    directory: TempDir,
}

impl Mac {
    pub fn new() -> Self {
        let mac = Self {
            directory: tempfile::tempdir().expect("directory"),
        };
        mac.sql(SCHEMA);
        mac
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    pub fn database(&self) -> PathBuf {
        self.path("statev2.sqlite")
    }

    pub fn connection(&self) -> Connection {
        Connection::open(self.database()).expect("database")
    }

    pub fn sql(&self, text: &str) {
        self.connection().execute_batch(text).expect("sql");
    }

    pub fn homes(&self) -> Homes {
        Homes {
            claude: self.path("claude"),
            codex: self.path("codex"),
        }
    }

    pub fn backup(&self) -> Backup {
        let folder = self.path("backup");
        std::fs::create_dir_all(&folder).expect("folder");
        Backup::new(&folder, &self.database(), self.homes())
    }

    pub fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, text).expect("write");
    }

    pub fn project(&self, name: &str) -> PathBuf {
        let folder = self.path(name);
        std::fs::create_dir_all(&folder).expect("folder");
        self.connection()
            .execute(
                "INSERT INTO projection_projects VALUES (?1, ?1, ?2, NULL)",
                [name, &folder.display().to_string()],
            )
            .expect("project");
        folder
    }

    pub fn thread(&self, project: &str, id: &str, title: &str, sessions: &[(&str, &str)]) {
        let connection = self.connection();
        let place = json!({"worktreePath": null, "branch": "main"}).to_string();
        connection
            .execute(
                "INSERT INTO orchestration_v2_projection_threads
                 VALUES (?1, ?2, ?3, '2026', NULL, NULL, ?4)",
                [id, project, title, &place],
            )
            .expect("thread");
        for (driver, session) in sessions {
            let payload = json!({"nativeThreadRef": {"nativeId": session}}).to_string();
            connection
                .execute(
                    "INSERT INTO orchestration_v2_projection_provider_threads VALUES (?1, ?2, ?3, ?4)",
                    [&format!("{id}-{session}"), id, driver, &payload],
                )
                .expect("session");
        }
    }
}
