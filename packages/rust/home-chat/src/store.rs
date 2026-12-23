use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{Connection, OpenFlags, OptionalExtension as _, Row, params};

use super::alerts::AlertCard;
use super::cards::Card;
use super::model::{
    Attachment, ErrorKey, Kind, Message, PREVIEW_CHARS, Preview, Quote, Role, Session, SessionKind,
    SessionPatch, Status,
};
use super::preview::{card_preview, plain_preview};
use super::suggestions::Suggestion;

pub const QUOTE_CHARS: usize = 200;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chat_messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL,
    client_id TEXT UNIQUE,
    role TEXT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    reply_to TEXT,
    request_id TEXT,
    status TEXT NOT NULL,
    error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    attachments TEXT,
    transcript TEXT,
    alert TEXT,
    alert_key TEXT
);
CREATE INDEX IF NOT EXISTS chat_messages_version ON chat_messages(version);
CREATE INDEX IF NOT EXISTS chat_messages_request ON chat_messages(request_id);
CREATE TABLE IF NOT EXISTS chat_sessions (
    id TEXT PRIMARY KEY,
    title TEXT,
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS chat_version (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    value INTEGER NOT NULL
);
INSERT OR IGNORE INTO chat_version (id, value) VALUES (1, 0);
";

const ALERT_INDEX: &str =
    "CREATE UNIQUE INDEX IF NOT EXISTS chat_messages_alert ON chat_messages(alert_key);
CREATE INDEX IF NOT EXISTS chat_messages_session ON chat_messages(session_id, seq);";

const COLUMNS: &str = "m.seq, m.id, m.version, m.client_id, m.role, m.kind, m.text, m.status, \
     m.error, m.created_at, m.updated_at, q.id, q.role, q.text, m.attachments, m.transcript, m.alert, m.session_id, m.card, m.suggestions";

const ADDED_COLUMNS: [(&str, &str); 8] = [
    ("attachments", "TEXT"),
    ("transcript", "TEXT"),
    ("alert", "TEXT"),
    ("alert_key", "TEXT"),
    ("session_id", "TEXT"),
    ("card", "TEXT"),
    ("suggestions", "TEXT"),
    ("notify_version", "INTEGER"),
];

const SESSION_COLUMNS: &str = "s.id, s.title, s.pinned, s.archived, s.created_at, s.updated_at, \
     m.role, m.kind, m.text, m.transcript, m.status, m.created_at, s.kind, m.card";

const ADDED_SESSION_COLUMNS: [(&str, &str); 1] = [("kind", "TEXT")];

const ARCHIVE_COLUMNS: &str = "id, version, client_id, role, kind, text, reply_to, request_id, \
     status, error, created_at, updated_at, attachments, transcript, alert, alert_key, session_id";

const SESSION_FROM: &str = "chat_sessions s LEFT JOIN chat_messages m ON m.seq = \
     (SELECT MAX(seq) FROM chat_messages WHERE session_id = s.id)";

const SESSION_ORDER: &str = "ORDER BY CASE s.kind WHEN 'speaker' THEN 0 WHEN 'alerts' THEN 1 WHEN 'watch' THEN 2 ELSE 3 END, \
     s.pinned DESC, \
     MAX(s.updated_at, COALESCE(m.created_at, 0)) DESC";

const FROM: &str = "chat_messages m LEFT JOIN chat_messages q ON q.id = m.reply_to";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("chat storage: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("chat storage: quoted message not found")]
    ReplyNotFound,
    #[error("chat storage: message not found")]
    NotFound,
    #[error("chat storage: session not found")]
    SessionNotFound,
    #[error("chat storage: session is protected")]
    SessionProtected,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedSession {
    pub id: String,
    pub title: Option<String>,
    pub kind: Option<SessionKind>,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedMessage {
    pub id: String,
    pub client_id: Option<String>,
    pub role: String,
    pub kind: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub request_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub attachments: Option<String>,
    pub transcript: Option<String>,
    pub alert: Option<String>,
    pub alert_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedConversation {
    pub session: ArchivedSession,
    pub messages: Vec<ArchivedMessage>,
}

pub struct NewTurn<'a> {
    pub session_id: &'a str,
    pub client_id: &'a str,
    pub text: &'a str,
    pub kind: Kind,
    pub attachments: &'a [Attachment],
    pub reply_to: Option<&'a str>,
    pub user_id: String,
    pub reply_id: String,
    pub now: i64,
}

pub struct Update<'a> {
    pub text: Option<&'a str>,
    pub status: Status,
    pub error: Option<ErrorKey>,
    pub now: i64,
}

pub struct Store {
    connection: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            let _created = std::fs::create_dir_all(parent);
        }
        Self::from_connection(Connection::open(path)?)
    }

    pub fn open_read_only(path: &Path) -> Result<Self, StoreError> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn in_memory() -> Result<Self, StoreError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, StoreError> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.execute_batch(SCHEMA)?;
        migrate(&connection)?;
        connection.execute_batch(ALERT_INDEX)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn with<T>(
        &self,
        action: impl FnOnce(&mut Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut connection = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        action(&mut connection)
    }

    pub fn cursor(&self) -> Result<i64, StoreError> {
        self.with(|connection| {
            Ok(connection.query_row(
                &format!("SELECT MAX(value, {STORED_VERSION}) FROM chat_version"),
                [],
                |row| row.get(0),
            )?)
        })
    }

    pub fn mark_notified(&self, id: &str) -> Result<(), StoreError> {
        self.with(|connection| {
            connection.execute(
                "UPDATE chat_messages SET notify_version = version WHERE id = ?1",
                params![id],
            )?;
            Ok(())
        })
    }

    pub fn notify_version(&self, id: &str) -> Result<Option<i64>, StoreError> {
        self.with(|connection| {
            Ok(connection
                .query_row(
                    "SELECT notify_version FROM chat_messages WHERE id = ?1",
                    params![id],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    pub fn insert_turn(&self, turn: &NewTurn<'_>) -> Result<(Message, Message, bool), StoreError> {
        self.with(|connection| insert_turn(connection, turn, Status::Pending))
    }

    pub fn insert_external_turn(
        &self,
        turn: &NewTurn<'_>,
    ) -> Result<(Message, Message, bool), StoreError> {
        self.with(|connection| insert_turn(connection, turn, Status::Streaming))
    }

    pub fn get(&self, id: &str) -> Result<Option<Message>, StoreError> {
        self.with(|connection| fetch(connection, id))
    }

    pub fn request_of(&self, reply_id: &str) -> Result<Option<Message>, StoreError> {
        self.with(|connection| {
            let request: Option<Option<String>> = connection
                .query_row(
                    "SELECT request_id FROM chat_messages WHERE id = ?1",
                    params![reply_id],
                    |row| row.get(0),
                )
                .optional()?;
            request
                .flatten()
                .map_or(Ok(None), |id: String| fetch(connection, &id))
        })
    }

    pub fn page_before(
        &self,
        scope: &Scope<'_>,
        before: Option<i64>,
        limit: usize,
    ) -> Result<(Vec<Message>, bool), StoreError> {
        let bound = before.unwrap_or(i64::MAX);
        let fetch_limit = i64::try_from(limit + 1).unwrap_or(i64::MAX);
        let mut rows = self.with(|connection| {
            query(
                connection,
                &format!(
                    "SELECT {COLUMNS} FROM {FROM} WHERE m.seq < ?1 AND {SCOPED} ORDER BY m.seq DESC LIMIT ?2"
                ),
                bound,
                fetch_limit,
                scope,
            )
        })?;
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        rows.reverse();
        Ok((rows, has_more))
    }

    pub fn changed_after(
        &self,
        scope: &Scope<'_>,
        version: i64,
        limit: usize,
    ) -> Result<Vec<Message>, StoreError> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.with(|connection| {
            query(
                connection,
                &format!(
                    "SELECT {COLUMNS} FROM {FROM} WHERE m.version > ?1 AND {SCOPED} ORDER BY m.version ASC LIMIT ?2"
                ),
                version,
                limit,
                scope,
            )
        })
    }

    pub fn adopt_legacy(&self, session_id: &str, now: i64) -> Result<(), StoreError> {
        self.with(|connection| {
            let transaction = connection.transaction()?;
            transaction.execute(
                "INSERT OR IGNORE INTO chat_sessions (id, created_at, updated_at) \
                 VALUES (?1, ?2, ?2)",
                params![session_id, now],
            )?;
            transaction.execute(
                "UPDATE chat_messages SET session_id = ?1 WHERE session_id IS NULL",
                params![session_id],
            )?;
            transaction.commit()?;
            Ok(())
        })
    }

    pub fn sessions(&self, archived: bool) -> Result<Vec<Session>, StoreError> {
        self.with(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {SESSION_COLUMNS} FROM {SESSION_FROM} WHERE s.archived = ?1 {SESSION_ORDER}"
            ))?;
            let rows = statement
                .query_map(params![i64::from(archived)], read_session)?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    pub fn session(&self, id: &str) -> Result<Option<Session>, StoreError> {
        self.with(|connection| fetch_session(connection, id))
    }

    pub fn create_session(
        &self,
        id: &str,
        title: Option<&str>,
        now: i64,
    ) -> Result<Session, StoreError> {
        self.with(|connection| {
            connection.execute(
                "INSERT INTO chat_sessions (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                params![id, title, now],
            )?;
            fetch_session(connection, id)?.ok_or(StoreError::SessionNotFound)
        })
    }

    pub fn patch_session(
        &self,
        id: &str,
        patch: &SessionPatch,
        now: i64,
    ) -> Result<Session, StoreError> {
        self.with(|connection| {
            if patch.archived == Some(true) && session_kind(connection, id)?.is_some() {
                return Err(StoreError::SessionProtected);
            }
            let changed = connection.execute(
                "UPDATE chat_sessions SET title = COALESCE(?2, title), \
                 pinned = COALESCE(?3, pinned), archived = COALESCE(?4, archived), \
                 updated_at = ?5 WHERE id = ?1",
                params![
                    id,
                    patch.title,
                    patch.pinned.map(i64::from),
                    patch.archived.map(i64::from),
                    now
                ],
            )?;
            if changed == 0 {
                return Err(StoreError::SessionNotFound);
            }
            fetch_session(connection, id)?.ok_or(StoreError::SessionNotFound)
        })
    }

    pub fn ensure_session(
        &self,
        id: &str,
        title: &str,
        kind: SessionKind,
        now: i64,
    ) -> Result<Session, StoreError> {
        self.with(|connection| {
            connection.execute(
                "INSERT INTO chat_sessions (id, title, pinned, kind, created_at, updated_at) \
                 VALUES (?1, ?2, 1, ?3, ?4, ?4) \
                 ON CONFLICT(id) DO UPDATE SET title = ?2, kind = ?3, pinned = 1, archived = 0",
                params![id, title, kind.as_str(), now],
            )?;
            fetch_session(connection, id)?.ok_or(StoreError::SessionNotFound)
        })
    }

    pub fn retire_system_sessions(
        &self,
        keep: &[&str],
        now: i64,
    ) -> Result<Vec<Session>, StoreError> {
        self.with(|connection| {
            let transaction = connection.transaction()?;
            let orphans: Vec<String> = {
                let mut statement =
                    transaction.prepare("SELECT id FROM chat_sessions WHERE kind IS NOT NULL")?;
                let ids: Vec<String> = statement
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<_, _>>()?;
                ids.into_iter()
                    .filter(|id| !keep.contains(&id.as_str()))
                    .collect()
            };
            for id in &orphans {
                transaction.execute(
                    "UPDATE chat_sessions SET kind = NULL, pinned = 0, archived = 1, \
                     updated_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
            let mut retired = Vec::new();
            for id in &orphans {
                if let Some(session) = fetch_session(&transaction, id)? {
                    retired.push(session);
                }
            }
            transaction.commit()?;
            Ok(retired)
        })
    }

    pub fn unfinished_in(&self, session_id: &str) -> Result<Vec<String>, StoreError> {
        self.with(|connection| {
            let mut statement = connection.prepare(
                "SELECT id FROM chat_messages WHERE session_id = ?1 AND role = 'assistant' \
                 AND status IN ('pending', 'streaming') ORDER BY seq ASC",
            )?;
            let rows = statement
                .query_map(params![session_id], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    pub fn export_sessions(&self) -> Result<Vec<ArchivedSession>, StoreError> {
        self.with(|connection| {
            let kind = if has_column(connection, "chat_sessions", "kind")? {
                "kind"
            } else {
                "NULL"
            };
            let mut statement = connection.prepare(&format!(
                "SELECT id, title, {kind}, pinned, archived, created_at, updated_at \
                 FROM chat_sessions ORDER BY created_at ASC"
            ))?;
            let rows = statement
                .query_map([], read_archived_session)?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    pub fn export_messages(&self, session_id: &str) -> Result<Vec<ArchivedMessage>, StoreError> {
        self.with(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {ARCHIVE_COLUMNS} FROM chat_messages WHERE session_id = ?1 ORDER BY seq ASC"
            ))?;
            let rows = statement
                .query_map(params![session_id], read_archived_message)?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        })
    }

    pub fn import(&self, conversation: &ArchivedConversation) -> Result<usize, StoreError> {
        self.with(|connection| import_conversation(connection, conversation))
    }

    pub fn title_if_missing(&self, id: &str, title: &str) -> Result<bool, StoreError> {
        self.with(|connection| {
            let changed = connection.execute(
                "UPDATE chat_sessions SET title = ?2 WHERE id = ?1 AND (title IS NULL OR title = '')",
                params![id, title],
            )?;
            Ok(changed > 0)
        })
    }

    pub fn delete_session(&self, id: &str) -> Result<Vec<Attachment>, StoreError> {
        self.with(|connection| {
            let transaction = connection.transaction()?;
            if session_kind(&transaction, id)?.is_some() {
                return Err(StoreError::SessionProtected);
            }
            let attachments = session_attachments(&transaction, id)?;
            transaction.execute(
                "DELETE FROM chat_messages WHERE session_id = ?1",
                params![id],
            )?;
            let removed =
                transaction.execute("DELETE FROM chat_sessions WHERE id = ?1", params![id])?;
            if removed == 0 {
                return Err(StoreError::SessionNotFound);
            }
            transaction.commit()?;
            Ok(attachments)
        })
    }

    pub fn attachment_lists(&self) -> Result<Vec<String>, StoreError> {
        self.with(|connection| {
            let mut statement = connection
                .prepare("SELECT attachments FROM chat_messages WHERE attachments IS NOT NULL")?;
            let lists = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(lists)
        })
    }

    pub fn first_user_text(&self, session_id: &str) -> Result<Option<String>, StoreError> {
        self.with(|connection| {
            Ok(connection
                .query_row(
                    "SELECT COALESCE(NULLIF(text, ''), transcript) FROM chat_messages \
                     WHERE session_id = ?1 AND role = 'user' ORDER BY seq ASC LIMIT 1",
                    params![session_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    pub fn upsert_alert(
        &self,
        session_id: &str,
        id: &str,
        card: &AlertCard,
        text: &str,
        now: i64,
    ) -> Result<(Message, bool), StoreError> {
        let encoded = serde_json::to_string(card).unwrap_or_default();
        let key = card.key();
        self.with(|connection| {
            let transaction = connection.transaction()?;
            let existing: Option<String> = transaction
                .query_row(
                    "SELECT id FROM chat_messages WHERE alert_key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            let version = next_version(&transaction)?;
            let target = existing.clone().unwrap_or_else(|| id.to_owned());
            match existing {
                Some(_) => transaction.execute(
                    "UPDATE chat_messages SET text = ?2, alert = ?3, version = ?4, updated_at = ?5 \
                     WHERE id = ?1",
                    params![target, text, encoded, version, now],
                )?,
                None => transaction.execute(
                    "INSERT INTO chat_messages (id, version, role, kind, text, status, created_at, \
                     updated_at, alert, alert_key, session_id) \
                     VALUES (?1, ?2, 'system', 'alert', ?3, 'done', ?4, ?4, ?5, ?6, ?7)",
                    params![target, version, text, now, encoded, key, session_id],
                )?,
            };
            let message = fetch(&transaction, &target)?.ok_or(StoreError::NotFound)?;
            transaction.commit()?;
            Ok((message, existing.is_none()))
        })
    }

    pub fn insert_note(
        &self,
        session_id: &str,
        id: &str,
        text: &str,
        now: i64,
    ) -> Result<Message, StoreError> {
        self.insert_card(session_id, id, text, None, now)
    }

    pub fn insert_card(
        &self,
        session_id: &str,
        id: &str,
        text: &str,
        card: Option<&Card>,
        now: i64,
    ) -> Result<Message, StoreError> {
        let encoded = card.map(encode_card);
        self.with(|connection| {
            if fetch_session(connection, session_id)?.is_none() {
                return Err(StoreError::SessionNotFound);
            }
            let version = next_version(connection)?;
            connection.execute(
                "INSERT INTO chat_messages (id, version, role, kind, text, status, created_at, \
                 updated_at, session_id, card) VALUES (?1, ?2, 'assistant', 'text', ?3, 'done', ?4, ?4, ?5, ?6)",
                params![id, version, text, now, session_id, encoded],
            )?;
            fetch(connection, id)?.ok_or(StoreError::NotFound)
        })
    }

    pub fn update_card(
        &self,
        id: &str,
        text: Option<&str>,
        card: &Card,
        now: i64,
    ) -> Result<Message, StoreError> {
        let encoded = encode_card(card);
        self.with(|connection| {
            let transaction = connection.transaction()?;
            let version = next_version(&transaction)?;
            let changed = transaction.execute(
                "UPDATE chat_messages SET card = ?2, text = COALESCE(?3, text), version = ?4, \
                 updated_at = ?5 WHERE id = ?1",
                params![id, encoded, text, version, now],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound);
            }
            let message = fetch(&transaction, id)?.ok_or(StoreError::NotFound)?;
            transaction.commit()?;
            Ok(message)
        })
    }

    pub fn set_suggestions(
        &self,
        id: &str,
        suggestions: &[Suggestion],
        now: i64,
    ) -> Result<Message, StoreError> {
        let encoded = (!suggestions.is_empty())
            .then(|| serde_json::to_string(suggestions).unwrap_or_default());
        self.with(|connection| {
            let transaction = connection.transaction()?;
            let version = next_version(&transaction)?;
            let changed = transaction.execute(
                "UPDATE chat_messages SET suggestions = ?2, version = ?3, updated_at = ?4 \
                 WHERE id = ?1",
                params![id, encoded, version, now],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound);
            }
            let message = fetch(&transaction, id)?.ok_or(StoreError::NotFound)?;
            transaction.commit()?;
            Ok(message)
        })
    }

    pub fn set_transcript(
        &self,
        id: &str,
        transcript: &str,
        now: i64,
    ) -> Result<Message, StoreError> {
        self.with(|connection| {
            let version = next_version(connection)?;
            connection.execute(
                "UPDATE chat_messages SET transcript = ?2, version = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, transcript, version, now],
            )?;
            fetch(connection, id)?.ok_or(StoreError::NotFound)
        })
    }

    pub fn update(&self, id: &str, update: &Update<'_>) -> Result<Message, StoreError> {
        self.with(|connection| update_message(connection, id, update))
    }

    pub fn recover(&self, now: i64) -> Result<(Vec<String>, Vec<Message>), StoreError> {
        let interrupted = self.with(|connection| ids(connection, "streaming"))?;
        let failed = interrupted
            .iter()
            .map(|id| {
                self.update(
                    id,
                    &Update {
                        text: None,
                        status: Status::Failed,
                        error: Some(ErrorKey::ChatInterrupted),
                        now,
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let pending = self.with(|connection| ids(connection, "pending"))?;
        Ok((pending, failed))
    }
}

fn ids(connection: &Connection, status: &str) -> Result<Vec<String>, StoreError> {
    let mut statement =
        connection.prepare("SELECT id FROM chat_messages WHERE status = ?1 ORDER BY seq ASC")?;
    let rows = statement
        .query_map(params![status], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

const SCOPED: &str = "(?3 = 1 OR m.kind <> 'alert') AND (?4 IS NULL OR m.session_id = ?4)";

pub struct Scope<'a> {
    pub session: Option<&'a str>,
    pub include_alerts: bool,
}

fn query(
    connection: &Connection,
    sql: &str,
    bound: i64,
    limit: i64,
    scope: &Scope<'_>,
) -> Result<Vec<Message>, StoreError> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement
        .query_map(
            params![bound, limit, i64::from(scope.include_alerts), scope.session],
            read_message,
        )?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

fn session_attachments(connection: &Connection, id: &str) -> Result<Vec<Attachment>, StoreError> {
    let mut statement = connection.prepare(
        "SELECT attachments FROM chat_messages WHERE session_id = ?1 AND attachments IS NOT NULL",
    )?;
    let encoded: Vec<String> = statement
        .query_map(params![id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(encoded
        .iter()
        .filter_map(|raw| serde_json::from_str::<Vec<Attachment>>(raw).ok())
        .flatten()
        .collect())
}

fn fetch_session(connection: &Connection, id: &str) -> Result<Option<Session>, StoreError> {
    Ok(connection
        .query_row(
            &format!("SELECT {SESSION_COLUMNS} FROM {SESSION_FROM} WHERE s.id = ?1"),
            params![id],
            read_session,
        )
        .optional()?)
}

fn read_session(row: &Row<'_>) -> rusqlite::Result<Session> {
    let role: Option<String> = row.get(6)?;
    let preview = match role {
        Some(role) => Some(read_preview(row, &role)?),
        None => None,
    };
    let updated_at: i64 = row.get(5)?;
    let last_message: Option<i64> = row.get(11)?;
    Ok(Session {
        id: row.get(0)?,
        title: row
            .get::<_, Option<String>>(1)?
            .filter(|title| !title.is_empty()),
        kind: row
            .get::<_, Option<String>>(12)?
            .as_deref()
            .and_then(SessionKind::parse),
        pinned: row.get::<_, i64>(2)? != 0,
        archived: row.get::<_, i64>(3)? != 0,
        preview,
        created_at: row.get(4)?,
        updated_at: last_message.map_or(updated_at, |last| last.max(updated_at)),
    })
}

fn read_preview(row: &Row<'_>, role: &str) -> rusqlite::Result<Preview> {
    let text: String = row.get(8)?;
    let transcript: Option<String> = row.get(9)?;
    let card: Option<Card> = row
        .get::<_, Option<String>>(13)?
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let shown = match card {
        Some(card) => card_preview(&card),
        None if text.is_empty() => plain_preview(&transcript.unwrap_or_default()),
        None => plain_preview(&text),
    };
    Ok(Preview {
        role: Role::parse(role),
        kind: Kind::parse(&row.get::<_, String>(7)?),
        text: truncate(&shown, PREVIEW_CHARS),
        status: Status::parse(&row.get::<_, String>(10)?),
    })
}

fn insert_turn(
    connection: &mut Connection,
    turn: &NewTurn<'_>,
    reply_status: Status,
) -> Result<(Message, Message, bool), StoreError> {
    let transaction = connection.transaction()?;
    let existing: Option<String> = transaction
        .query_row(
            "SELECT id FROM chat_messages WHERE client_id = ?1",
            params![turn.client_id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(user_id) = existing {
        let user = fetch(&transaction, &user_id)?.ok_or(StoreError::NotFound)?;
        let reply = fetch_reply(&transaction, &user_id)?.ok_or(StoreError::NotFound)?;
        return Ok((user, reply, false));
    }
    if fetch_session(&transaction, turn.session_id)?.is_none() {
        return Err(StoreError::SessionNotFound);
    }
    let quoted_exists = turn.reply_to.map_or(Ok(true), |quoted| {
        transaction
            .query_row(
                "SELECT seq FROM chat_messages WHERE id = ?1 AND session_id = ?2",
                params![quoted, turn.session_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map(|found| found.is_some())
    })?;
    if !quoted_exists {
        return Err(StoreError::ReplyNotFound);
    }
    let version = next_version(&transaction)?;
    let reply_version = next_version(&transaction)?;
    transaction.execute(
        "INSERT INTO chat_messages (id, version, client_id, role, kind, text, reply_to, \
         request_id, status, error, created_at, updated_at, attachments, session_id) \
         VALUES (?1, ?2, ?3, 'user', ?7, ?4, ?5, NULL, 'done', NULL, ?6, ?6, ?8, ?9)",
        params![
            turn.user_id,
            version,
            turn.client_id,
            turn.text,
            turn.reply_to,
            turn.now,
            turn.kind.as_str(),
            encode_attachments(turn.attachments),
            turn.session_id
        ],
    )?;
    transaction.execute(
        "INSERT INTO chat_messages (id, version, client_id, role, kind, text, reply_to, \
         request_id, status, error, created_at, updated_at, session_id) \
         VALUES (?1, ?2, NULL, 'assistant', 'text', '', NULL, ?3, ?6, NULL, ?4, ?4, ?5)",
        params![
            turn.reply_id,
            reply_version,
            turn.user_id,
            turn.now,
            turn.session_id,
            reply_status.as_str()
        ],
    )?;
    let user = fetch(&transaction, &turn.user_id)?.ok_or(StoreError::NotFound)?;
    let reply = fetch(&transaction, &turn.reply_id)?.ok_or(StoreError::NotFound)?;
    transaction.commit()?;
    Ok((user, reply, true))
}

fn update_message(
    connection: &mut Connection,
    id: &str,
    update: &Update<'_>,
) -> Result<Message, StoreError> {
    let transaction = connection.transaction()?;
    let version = next_version(&transaction)?;
    let changed = transaction.execute(
        "UPDATE chat_messages SET text = COALESCE(?2, text), status = ?3, error = ?4, \
         version = ?5, updated_at = ?6 WHERE id = ?1",
        params![
            id,
            update.text,
            update.status.as_str(),
            update.error.map(ErrorKey::as_str),
            version,
            update.now
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    let message = fetch(&transaction, id)?.ok_or(StoreError::NotFound)?;
    transaction.commit()?;
    Ok(message)
}

fn migrate(connection: &Connection) -> Result<(), StoreError> {
    add_missing_columns(connection, "chat_messages", &ADDED_COLUMNS)?;
    add_missing_columns(connection, "chat_sessions", &ADDED_SESSION_COLUMNS)
}

fn add_missing_columns(
    connection: &Connection,
    table: &str,
    columns: &[(&str, &str)],
) -> Result<(), StoreError> {
    let mut statement =
        connection.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let present: Vec<String> = statement
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for (name, kind) in columns {
        if !present.iter().any(|column| column == name) {
            connection.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"))?;
        }
    }
    Ok(())
}

fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    let mut statement =
        connection.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let present: Vec<String> = statement
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(present.iter().any(|name| name == column))
}

fn session_kind(connection: &Connection, id: &str) -> Result<Option<SessionKind>, StoreError> {
    let raw: Option<Option<String>> = connection
        .query_row(
            "SELECT kind FROM chat_sessions WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw.flatten().as_deref().and_then(SessionKind::parse))
}

fn read_archived_session(row: &Row<'_>) -> rusqlite::Result<ArchivedSession> {
    Ok(ArchivedSession {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: row
            .get::<_, Option<String>>(2)?
            .as_deref()
            .and_then(SessionKind::parse),
        pinned: row.get::<_, i64>(3)? != 0,
        archived: row.get::<_, i64>(4)? != 0,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn read_archived_message(row: &Row<'_>) -> rusqlite::Result<ArchivedMessage> {
    Ok(ArchivedMessage {
        id: row.get(0)?,
        client_id: row.get(2)?,
        role: row.get(3)?,
        kind: row.get(4)?,
        text: row.get(5)?,
        reply_to: row.get(6)?,
        request_id: row.get(7)?,
        status: row.get(8)?,
        error: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        attachments: row.get(12)?,
        transcript: row.get(13)?,
        alert: row.get(14)?,
        alert_key: row.get(15)?,
    })
}

fn import_conversation(
    connection: &mut Connection,
    conversation: &ArchivedConversation,
) -> Result<usize, StoreError> {
    let transaction = connection.transaction()?;
    let session = &conversation.session;
    transaction.execute(
        "INSERT OR IGNORE INTO chat_sessions (id, title, pinned, archived, kind, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            session.id,
            session.title,
            i64::from(session.pinned),
            i64::from(session.archived),
            session.kind.map(SessionKind::as_str),
            session.created_at,
            session.updated_at
        ],
    )?;
    let mut imported = 0;
    for message in &conversation.messages {
        let version = next_version(&transaction)?;
        let (status, error) = settled(message);
        imported += transaction.execute(
            &format!(
                "INSERT OR IGNORE INTO chat_messages ({ARCHIVE_COLUMNS}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)"
            ),
            params![
                message.id,
                version,
                message.client_id,
                message.role,
                message.kind,
                message.text,
                message.reply_to,
                message.request_id,
                status,
                error,
                message.created_at,
                message.updated_at,
                message.attachments,
                message.transcript,
                message.alert,
                message.alert_key,
                session.id
            ],
        )?;
    }
    transaction.commit()?;
    Ok(imported)
}

fn settled(message: &ArchivedMessage) -> (&str, Option<&str>) {
    let unfinished =
        message.status == Status::Pending.as_str() || message.status == Status::Streaming.as_str();
    if unfinished {
        return (
            Status::Failed.as_str(),
            Some(ErrorKey::ChatInterrupted.as_str()),
        );
    }
    (message.status.as_str(), message.error.as_deref())
}

fn encode_card(card: &Card) -> String {
    serde_json::to_string(card).unwrap_or_default()
}

fn encode_attachments(attachments: &[Attachment]) -> Option<String> {
    (!attachments.is_empty()).then(|| serde_json::to_string(attachments).unwrap_or_default())
}

const STORED_VERSION: &str = "(SELECT COALESCE(MAX(version), 0) FROM chat_messages)";

fn next_version(connection: &Connection) -> Result<i64, rusqlite::Error> {
    connection.query_row(
        &format!(
            "UPDATE chat_version SET value = MAX(value, {STORED_VERSION}) + 1 RETURNING value"
        ),
        [],
        |row| row.get(0),
    )
}

fn fetch(connection: &Connection, id: &str) -> Result<Option<Message>, StoreError> {
    Ok(connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM {FROM} WHERE m.id = ?1"),
            params![id],
            read_message,
        )
        .optional()?)
}

fn fetch_reply(connection: &Connection, user_id: &str) -> Result<Option<Message>, StoreError> {
    Ok(connection
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM {FROM} WHERE m.request_id = ?1 ORDER BY m.seq DESC LIMIT 1"
            ),
            params![user_id],
            read_message,
        )
        .optional()?)
}

fn read_message(row: &Row<'_>) -> rusqlite::Result<Message> {
    let quote_id: Option<String> = row.get(11)?;
    let quote_role: Option<String> = row.get(12)?;
    let quote_text: Option<String> = row.get(13)?;
    let reply_to = quote_id.map(|id| Quote {
        id,
        role: Role::parse(quote_role.as_deref().unwrap_or_default()),
        text: truncate(quote_text.as_deref().unwrap_or_default(), QUOTE_CHARS),
    });
    let error: Option<String> = row.get(8)?;
    let attachments: Option<String> = row.get(14)?;
    Ok(Message {
        attachments: attachments
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
        transcript: row.get(15)?,
        session_id: row.get::<_, Option<String>>(17)?.unwrap_or_default(),
        alert: row
            .get::<_, Option<String>>(16)?
            .and_then(|raw| serde_json::from_str(&raw).ok()),
        card: row
            .get::<_, Option<String>>(18)?
            .and_then(|raw| serde_json::from_str(&raw).ok()),
        suggestions: row
            .get::<_, Option<String>>(19)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
        seq: row.get(0)?,
        id: row.get(1)?,
        version: row.get(2)?,
        client_id: row.get(3)?,
        role: Role::parse(&row.get::<_, String>(4)?),
        kind: Kind::parse(&row.get::<_, String>(5)?),
        text: row.get(6)?,
        status: Status::parse(&row.get::<_, String>(7)?),
        error: error.as_deref().and_then(ErrorKey::parse),
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        reply_to,
    })
}

#[must_use]
pub fn truncate(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text.to_owned(),
    }
}
