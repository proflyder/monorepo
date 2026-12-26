use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;

use crate::runner::SessionHandle;

const SCHEMA: &str = "
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    title TEXT,
    started_at REAL NOT NULL,
    last_active REAL NOT NULL,
    handle TEXT,
    prefix TEXT
);
CREATE INDEX IF NOT EXISTS sessions_prefix ON sessions (prefix);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    timestamp REAL NOT NULL,
    tool_name TEXT,
    finish_reason TEXT
);
CREATE INDEX IF NOT EXISTS messages_session ON messages (session_id, id);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS queued_turns (
    client_id TEXT PRIMARY KEY,
    prompt TEXT NOT NULL,
    channel TEXT,
    created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS agent_tasks (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    started_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS bot_messages (
    message INTEGER PRIMARY KEY,
    session TEXT NOT NULL,
    created_at REAL NOT NULL
);
";
const PREVIEW_CHARS: usize = 80;
const QUEUED_TURN_SECONDS: f64 = 30.0 * 24.0 * 3600.0;
const AGENT_TASK_SECONDS: f64 = 90.0 * 24.0 * 3600.0;
const BOT_MESSAGE_SECONDS: f64 = 90.0 * 24.0 * 3600.0;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("session {0} already exists")]
    Exists(String),
    #[error("storage: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionRow {
    pub id: String,
    pub source: String,
    pub title: Option<String>,
    pub started_at: f64,
    pub last_active: f64,
    pub message_count: i64,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MessageRow {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: Value,
    pub timestamp: f64,
    pub tool_name: Option<String>,
    pub finish_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedTurn {
    pub prompt: String,
    pub channel: Option<String>,
}

pub struct Store {
    connection: Mutex<Connection>,
}

#[must_use]
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

#[must_use]
pub fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| match part {
                Value::String(text) => Some(text.as_str()),
                Value::Object(_) => part["text"].as_str().or_else(|| part["content"].as_str()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

const SESSION_COLUMNS: &str = "s.id, s.source, s.title, s.started_at, s.last_active,
    (SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id),
    (SELECT m.content FROM messages m WHERE m.session_id = s.id AND m.role = 'user' ORDER BY m.id LIMIT 1)";

fn session_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    let preview: Option<String> = row.get(6)?;
    Ok(SessionRow {
        id: row.get(0)?,
        source: row.get(1)?,
        title: row.get(2)?,
        started_at: row.get(3)?,
        last_active: row.get(4)?,
        message_count: row.get(5)?,
        preview: preview.map(|raw| {
            let text =
                serde_json::from_str::<Value>(&raw).map_or(raw, |value| content_text(&value));
            text.chars().take(PREVIEW_CHARS).collect()
        }),
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self::with(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self, StoreError> {
        Self::with(Connection::open_in_memory()?)
    }

    fn with(connection: Connection) -> Result<Self, StoreError> {
        connection.execute_batch(SCHEMA)?;
        for prefix in crate::compaction::SESSION_KEYS {
            connection.execute(
                "DELETE FROM settings WHERE key GLOB ?1 || '.*'
                 AND substr(key, length(?1) + 2) NOT IN (SELECT id FROM sessions)",
                params![prefix],
            )?;
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn create(
        &self,
        id: &str,
        source: &str,
        title: Option<&str>,
    ) -> Result<SessionRow, StoreError> {
        let stamp = now();
        let inserted = self.lock().execute(
            "INSERT OR IGNORE INTO sessions (id, source, title, started_at, last_active) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id, source, title, stamp],
        )?;
        if inserted == 0 {
            return Err(StoreError::Exists(id.to_owned()));
        }
        self.get(id)?
            .ok_or_else(|| StoreError::Exists(id.to_owned()))
    }

    pub fn get(&self, id: &str) -> Result<Option<SessionRow>, StoreError> {
        Ok(self
            .lock()
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM sessions s WHERE s.id = ?1"),
                params![id],
                session_row,
            )
            .optional()?)
    }

    pub fn list(
        &self,
        source: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<SessionRow>, StoreError> {
        let connection = self.lock();
        let rows = connection
            .prepare(&format!(
                "SELECT {SESSION_COLUMNS} FROM sessions s WHERE (?1 IS NULL OR s.source = ?1)
                 ORDER BY s.last_active DESC LIMIT ?2 OFFSET ?3"
            ))?
            .query_map(params![source, limit, offset], session_row)?
            .collect::<Result<Vec<_>, _>>()?;
        drop(connection);
        Ok(rows)
    }

    pub fn set_title(
        &self,
        id: &str,
        title: Option<&str>,
    ) -> Result<Option<SessionRow>, StoreError> {
        let changed = self.lock().execute(
            "UPDATE sessions SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get(id)
    }

    pub fn delete(&self, id: &str) -> Result<bool, StoreError> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        for prefix in crate::compaction::SESSION_KEYS {
            transaction.execute(
                "DELETE FROM settings WHERE key = ?1 || '.' || ?2",
                params![prefix, id],
            )?;
        }
        let deleted = transaction.execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        transaction.commit()?;
        drop(connection);
        Ok(deleted > 0)
    }

    pub fn inactive(&self, pattern: &str, before: f64) -> Result<Vec<String>, StoreError> {
        let connection = self.lock();
        let ids = connection
            .prepare("SELECT id FROM sessions WHERE id GLOB ?1 AND last_active < ?2")?
            .query_map(params![pattern, before], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(connection);
        Ok(ids)
    }

    pub fn append(
        &self,
        id: &str,
        role: &str,
        content: &Value,
        tool_name: Option<&str>,
        finish_reason: Option<&str>,
    ) -> Result<(), StoreError> {
        let stamp = now();
        let connection = self.lock();
        connection.execute(
            "INSERT INTO messages (session_id, role, content, timestamp, tool_name, finish_reason)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                role,
                content.to_string(),
                stamp,
                tool_name,
                finish_reason
            ],
        )?;
        connection.execute(
            "UPDATE sessions SET last_active = ?2 WHERE id = ?1",
            params![id, stamp],
        )?;
        drop(connection);
        Ok(())
    }

    pub fn messages(&self, id: &str) -> Result<Vec<MessageRow>, StoreError> {
        let connection = self.lock();
        let rows = connection
            .prepare(
                "SELECT id, session_id, role, content, timestamp, tool_name, finish_reason
                 FROM messages WHERE session_id = ?1 ORDER BY id",
            )?
            .query_map(params![id], |row| {
                let raw: String = row.get(3)?;
                Ok(MessageRow {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    role: row.get(2)?,
                    content: serde_json::from_str(&raw).unwrap_or(Value::String(raw)),
                    timestamp: row.get(4)?,
                    tool_name: row.get(5)?,
                    finish_reason: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(connection);
        Ok(rows)
    }

    pub fn queue_turn(&self, client_id: &str, turn: &QueuedTurn) -> Result<(), StoreError> {
        let stamp = now();
        let connection = self.lock();
        connection.execute(
            "DELETE FROM queued_turns WHERE created_at < ?1",
            params![stamp - QUEUED_TURN_SECONDS],
        )?;
        connection.execute(
            "INSERT OR IGNORE INTO queued_turns (client_id, prompt, channel, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![client_id, turn.prompt, turn.channel, stamp],
        )?;
        drop(connection);
        Ok(())
    }

    pub fn queued_turn(&self, client_id: &str) -> Result<Option<QueuedTurn>, StoreError> {
        Ok(self
            .lock()
            .query_row(
                "SELECT prompt, channel FROM queued_turns WHERE client_id = ?1",
                params![client_id],
                |row| {
                    Ok(QueuedTurn {
                        prompt: row.get(0)?,
                        channel: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn link_message(&self, message: i64, session: &str) -> Result<(), StoreError> {
        let stamp = now();
        let connection = self.lock();
        connection.execute(
            "DELETE FROM bot_messages WHERE created_at < ?1",
            params![stamp - BOT_MESSAGE_SECONDS],
        )?;
        connection.execute(
            "INSERT OR REPLACE INTO bot_messages (message, session, created_at) VALUES (?1, ?2, ?3)",
            params![message, session, stamp],
        )?;
        drop(connection);
        Ok(())
    }

    pub fn remember_task(&self, id: &str, title: &str) -> Result<(), StoreError> {
        let stamp = now();
        let connection = self.lock();
        connection.execute(
            "DELETE FROM agent_tasks WHERE started_at < ?1",
            params![stamp - AGENT_TASK_SECONDS],
        )?;
        connection.execute(
            "INSERT OR REPLACE INTO agent_tasks (id, title, started_at) VALUES (?1, ?2, ?3)",
            params![id, title, stamp],
        )?;
        drop(connection);
        Ok(())
    }

    #[must_use]
    pub fn task_title(&self, id: &str) -> Option<String> {
        self.lock()
            .query_row(
                "SELECT title FROM agent_tasks WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn message_session(&self, message: i64) -> Result<Option<String>, StoreError> {
        Ok(self
            .lock()
            .query_row(
                "SELECT session FROM bot_messages WHERE message = ?1",
                params![message],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn forget_turn(&self, client_id: &str) -> Result<(), StoreError> {
        self.lock().execute(
            "DELETE FROM queued_turns WHERE client_id = ?1",
            params![client_id],
        )?;
        Ok(())
    }

    pub fn set_handle(&self, id: &str, handle: &SessionHandle) -> Result<(), StoreError> {
        let encoded = serde_json::to_string(handle).unwrap_or_default();
        self.lock().execute(
            "UPDATE sessions SET handle = ?2 WHERE id = ?1",
            params![id, encoded],
        )?;
        Ok(())
    }

    pub fn handle(&self, id: &str) -> Result<Option<SessionHandle>, StoreError> {
        let raw: Option<Option<String>> = self
            .lock()
            .query_row(
                "SELECT handle FROM sessions WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok()))
    }

    pub fn set_prefix(&self, id: &str, prefix: &str) -> Result<(), StoreError> {
        self.lock().execute(
            "UPDATE sessions SET prefix = ?2 WHERE id = ?1",
            params![id, prefix],
        )?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .lock()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.lock().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<(), StoreError> {
        self.lock()
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn settings(&self, prefix: &str) -> Result<Vec<(String, String)>, StoreError> {
        let connection = self.lock();
        let rows = connection
            .prepare("SELECT key, value FROM settings WHERE key GLOB ?1 || '*' ORDER BY key")?
            .query_map(params![prefix], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(connection);
        Ok(rows)
    }

    pub fn find_by_prefix(&self, prefix: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .lock()
            .query_row(
                "SELECT id FROM sessions WHERE prefix = ?1 ORDER BY last_active DESC LIMIT 1",
                params![prefix],
                |row| row.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::runner::SessionId;

    #[test]
    fn sessions_messages_and_handles_round_trip() {
        let store = Store::in_memory().unwrap();
        let created = store
            .create("app_1", "api_server", Some("Home app"))
            .unwrap();
        assert_eq!(created.message_count, 0);
        assert!(matches!(
            store.create("app_1", "api_server", None),
            Err(StoreError::Exists(_))
        ));
        store
            .append(
                "app_1",
                "user",
                &json!([{ "type": "text", "text": "hello there" }]),
                None,
                None,
            )
            .unwrap();
        store
            .append("app_1", "assistant", &json!("hi"), None, Some("stop"))
            .unwrap();
        let row = store.get("app_1").unwrap().unwrap();
        assert_eq!(row.message_count, 2);
        assert_eq!(row.preview.as_deref(), Some("hello there"));
        let messages = store.messages("app_1").unwrap();
        assert_eq!(messages[1].finish_reason.as_deref(), Some("stop"));
        assert_eq!(messages[1].content, json!("hi"));
        let handle = SessionHandle {
            id: SessionId::derive("t", "app_1", 0),
            channel: "api".into(),
            established: true,
            native_id: Some("n".into()),
            prompt: Some("p".into()),
        };
        store.set_handle("app_1", &handle).unwrap();
        assert_eq!(store.handle("app_1").unwrap(), Some(handle));
        store.set_prefix("app_1", "p1").unwrap();
        assert_eq!(
            store.find_by_prefix("p1").unwrap().as_deref(),
            Some("app_1")
        );
        store.create("tg_1", "telegram", None).unwrap();
        assert_eq!(store.list(Some("api_server"), 50, 0).unwrap().len(), 1);
        assert_eq!(store.list(None, 50, 0).unwrap().len(), 2);
        assert_eq!(
            store
                .set_title("app_1", Some("Renamed"))
                .unwrap()
                .unwrap()
                .title
                .as_deref(),
            Some("Renamed")
        );
        assert_eq!(store.set_title("missing", None).unwrap(), None);
        assert!(store.delete("app_1").unwrap());
        assert!(store.messages("app_1").unwrap().is_empty());
        assert!(!store.delete("app_1").unwrap());
        assert_eq!(store.setting("k").unwrap(), None);
        store.set_setting("k", "1").unwrap();
        store.set_setting("k", "2").unwrap();
        assert_eq!(store.setting("k").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn content_text_joins_text_parts() {
        assert_eq!(content_text(&json!("plain")), "plain");
        assert_eq!(
            content_text(
                &json!([{ "type": "text", "text": "a" }, { "type": "image_url", "image_url": {} }, { "type": "text", "text": "b" }])
            ),
            "a\n\nb"
        );
    }

    #[test]
    fn deleted_sessions_take_their_settings_and_old_ones_can_be_listed() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let store = Store::open(file.path()).unwrap();
        store.create("chat_1", "api_server", None).unwrap();
        store.create("app_1", "api_server", None).unwrap();
        for prefix in crate::compaction::SESSION_KEYS {
            store.set_setting(&format!("{prefix}.chat_1"), "1").unwrap();
            store.set_setting(&format!("{prefix}.gone"), "1").unwrap();
        }
        assert_eq!(store.inactive("chat_*", f64::MAX).unwrap(), ["chat_1"]);
        assert!(store.inactive("chat_*", 1.0).unwrap().is_empty());
        let left = |store: &Store, session: &str| {
            crate::compaction::SESSION_KEYS
                .iter()
                .filter(|prefix| {
                    store
                        .setting(&format!("{prefix}.{session}"))
                        .unwrap()
                        .is_some()
                })
                .count()
        };
        assert!(store.delete("chat_1").unwrap());
        assert_eq!(left(&store, "chat_1"), 0);
        store.create("chat_2", "api_server", None).unwrap();
        store.set_setting("compaction.context.chat_2", "1").unwrap();
        drop(store);
        let store = Store::open(file.path()).unwrap();
        assert_eq!(left(&store, "gone"), 0);
        assert_eq!(left(&store, "chat_2"), 1);
    }
}
