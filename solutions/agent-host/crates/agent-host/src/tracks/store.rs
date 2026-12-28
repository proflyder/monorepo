use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_work::StartWork;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::keys;
use crate::watch::{Link, Reply};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tracks (
    id TEXT PRIMARY KEY,
    seq INTEGER NOT NULL,
    status TEXT NOT NULL,
    body TEXT NOT NULL,
    updated INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS track_cards (
    message INTEGER PRIMARY KEY,
    track TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS track_edits (
    message INTEGER PRIMARY KEY,
    card INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS track_workers (
    press TEXT PRIMARY KEY,
    track TEXT NOT NULL,
    state TEXT NOT NULL,
    thread TEXT,
    cursor INTEGER NOT NULL DEFAULT 0,
    handled INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS track_worker_prompts (
    message INTEGER PRIMARY KEY,
    card INTEGER NOT NULL,
    action TEXT NOT NULL
);
";
const WORKER_COLUMNS: &str = "press, track, state, thread, cursor, handled, launch";
const ADDED_WORKER_COLUMNS: [(&str, &str); 2] =
    [("backend", "TEXT NOT NULL DEFAULT ''"), ("launch", "TEXT")];
const BACKEND: &str = "hub";
const MAX_HISTORY: usize = 50;
const MAX_SOURCES: usize = 50;
const MAX_LINKS: usize = 20;
const MAX_TEXT_CHARS: usize = 2000;
pub const MAX_OPEN: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackStatus {
    WaitingMe,
    WaitingOthers,
    #[default]
    InProgress,
    Done,
}

impl TrackStatus {
    pub const OPEN: [Self; 3] = [Self::WaitingMe, Self::WaitingOthers, Self::InProgress];

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        serde_json::from_value(Value::String(raw.trim().to_ascii_lowercase())).ok()
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WaitingMe => "waiting_me",
            Self::WaitingOthers => "waiting_others",
            Self::InProgress => "in_progress",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyState {
    #[default]
    Open,
    Sent,
    Skipped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackReply {
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub draft: String,
    #[serde(default)]
    pub state: ReplyState,
}

impl TrackReply {
    #[must_use]
    pub fn reply(&self) -> Reply {
        Reply {
            target: self.target.clone(),
            label: self.label.clone(),
            draft: self.draft.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub at: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub status: TrackStatus,
    #[serde(default)]
    pub next_step: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub history: Vec<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<TrackReply>,
    pub created: i64,
    pub updated: i64,
}

impl Track {
    #[must_use]
    pub fn open_reply(&self) -> Option<&TrackReply> {
        self.reply
            .as_ref()
            .filter(|reply| reply.state == ReplyState::Open)
    }

    #[must_use]
    pub fn reply_target(&self) -> Option<&str> {
        self.reply
            .as_ref()
            .map(|reply| reply.target.trim())
            .filter(|target| !target.is_empty())
    }

    #[must_use]
    pub fn can_propose(&self) -> bool {
        self.status == TrackStatus::WaitingMe
            && self.open_reply().is_none()
            && self.reply_target().is_some()
    }

    fn note(&mut self, text: &str, now: i64) {
        let text = clip(text);
        if text.is_empty() {
            return;
        }
        self.history.push(Note { at: now, text });
        let extra = self.history.len().saturating_sub(MAX_HISTORY);
        self.history.drain(..extra);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Upsert {
    pub id: Option<String>,
    pub title: Option<String>,
    pub status: Option<TrackStatus>,
    pub next_step: Option<String>,
    pub links: Option<Vec<Link>>,
    pub sources: Vec<String>,
    pub note: Option<String>,
    pub reply: Option<Option<Reply>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upserted {
    pub track: Track,
    pub created: bool,
    pub reply_proposed: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TrackError {
    #[error("track {0} does not exist")]
    Missing(String),
    #[error("{0}")]
    Invalid(String),
    #[error("storage: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("storage: {0}")]
    Json(#[from] serde_json::Error),
}

fn merge_sources(track: &mut Track, sources: Vec<String>) {
    for source in sources {
        if !source.is_empty() && !track.sources.contains(&source) {
            track.sources.push(source);
        }
    }
    let extra = track.sources.len().saturating_sub(MAX_SOURCES);
    track.sources.drain(..extra);
}

fn clip(text: &str) -> String {
    home_chat::store::truncate(text.trim(), MAX_TEXT_CHARS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    Starting,
    Running,
    Asking,
    Blocked,
    Done,
    Failed,
    Stopped,
    Gone,
}

impl WorkerState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Asking => "asking",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Gone => "gone",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw {
            "starting" => Self::Starting,
            "running" => Self::Running,
            "asking" => Self::Asking,
            "blocked" => Self::Blocked,
            "done" => Self::Done,
            "stopped" => Self::Stopped,
            "gone" => Self::Gone,
            _ => Self::Failed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub press: String,
    pub track: String,
    pub state: WorkerState,
    pub thread: String,
    pub cursor: i64,
    pub handled: i64,
    pub launch: Option<StartWork>,
}

pub struct TrackStore {
    connection: Mutex<Connection>,
}

impl TrackStore {
    pub fn open(path: &Path) -> Result<Self, TrackError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self::with(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self, TrackError> {
        Self::with(Connection::open_in_memory()?)
    }

    fn with(connection: Connection) -> Result<Self, TrackError> {
        connection.execute_batch(SCHEMA)?;
        Self::add_worker_columns(&connection)?;
        Self::backfill_keys(&connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn add_worker_columns(connection: &Connection) -> Result<(), TrackError> {
        for (column, kind) in ADDED_WORKER_COLUMNS {
            let known: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM pragma_table_info('track_workers') WHERE name = ?1)",
                params![column],
                |row| row.get(0),
            )?;
            if !known {
                connection.execute_batch(&format!(
                    "ALTER TABLE track_workers ADD COLUMN {column} {kind}"
                ))?;
            }
        }
        Ok(())
    }

    fn backfill_keys(connection: &Connection) -> Result<(), TrackError> {
        let mut statement = connection.prepare("SELECT seq, body FROM tracks")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut changed = Vec::new();
        for row in rows {
            let (seq, body) = row?;
            let mut track: Track = serde_json::from_str(&body)?;
            let before = track.sources.clone();
            let canonical = track
                .sources
                .iter()
                .map(|source| keys::canonical(source))
                .collect();
            track.sources = Vec::new();
            merge_sources(&mut track, canonical);
            let link_keys = keys::link_keys(&track.links);
            merge_sources(&mut track, link_keys);
            if track.sources != before {
                changed.push((track, seq));
            }
        }
        for (track, seq) in changed {
            Self::write(connection, &track, seq)?;
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn locked<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, TrackError>,
    ) -> Result<T, TrackError> {
        work(&self.lock())
    }

    pub fn list(&self, include_done: bool) -> Result<Vec<Track>, TrackError> {
        self.locked(|connection| {
            let mut statement = connection.prepare(
                "SELECT body FROM tracks WHERE ?1 OR status != 'done' ORDER BY updated DESC, seq DESC",
            )?;
            let rows =
                statement.query_map(params![include_done], |row| row.get::<_, String>(0))?;
            let mut tracks = Vec::new();
            for row in rows {
                tracks.push(serde_json::from_str(&row?)?);
            }
            Ok(tracks)
        })
    }

    pub fn get(&self, id: &str) -> Result<Track, TrackError> {
        Self::read(&self.lock(), id)
    }

    fn read(connection: &Connection, id: &str) -> Result<Track, TrackError> {
        let body: Option<String> = connection
            .query_row(
                "SELECT body FROM tracks WHERE id = ?1",
                params![id.trim()],
                |row| row.get(0),
            )
            .optional()?;
        let body = body.ok_or_else(|| TrackError::Missing(id.trim().to_owned()))?;
        Ok(serde_json::from_str(&body)?)
    }

    fn write(connection: &Connection, track: &Track, seq: i64) -> Result<(), TrackError> {
        connection.execute(
            "INSERT INTO tracks (id, seq, status, body, updated) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET status = ?3, body = ?4, updated = ?5",
            params![
                track.id,
                seq,
                track.status.as_str(),
                serde_json::to_string(track)?,
                track.updated
            ],
        )?;
        Ok(())
    }

    pub fn find_open_by_source(&self, source: &str) -> Result<Option<Track>, TrackError> {
        let source = keys::canonical(source);
        if source.is_empty() {
            return Ok(None);
        }
        self.locked(|connection| Self::find_open(connection, &[source]))
    }

    fn find_open(connection: &Connection, wanted: &[String]) -> Result<Option<Track>, TrackError> {
        if wanted.is_empty() {
            return Ok(None);
        }
        let mut statement = connection.prepare(
            "SELECT body FROM tracks WHERE status != 'done' ORDER BY updated DESC, seq DESC",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        for row in rows {
            let track: Track = serde_json::from_str(&row?)?;
            let link_keys = keys::link_keys(&track.links);
            let known = |key: &String| track.sources.contains(key) || link_keys.contains(key);
            if wanted.iter().any(known) {
                return Ok(Some(track));
            }
        }
        Ok(None)
    }

    pub fn upsert(&self, request: Upsert, now: i64) -> Result<Upserted, TrackError> {
        let sources: Vec<String> = request
            .sources
            .iter()
            .map(|source| keys::canonical(source))
            .filter(|source| !source.is_empty())
            .collect();
        let mut wanted = sources.clone();
        if let Some(links) = &request.links {
            wanted.extend(keys::link_keys(links));
        }
        self.locked(|connection| {
            let existing = match request.id.as_deref().map(str::trim) {
                Some(id) if !id.is_empty() => Some(Self::read(connection, id)?),
                _ => Self::find_open(connection, &wanted)?,
            };
            let (mut track, created, seq) = if let Some(track) = existing {
                let seq: i64 = connection.query_row(
                    "SELECT seq FROM tracks WHERE id = ?1",
                    params![track.id],
                    |row| row.get(0),
                )?;
                (track, false, seq)
            } else {
                let title = request
                    .title
                    .as_deref()
                    .map(clip)
                    .filter(|title| !title.is_empty())
                    .ok_or_else(|| {
                        TrackError::Invalid("title is required for a new track".into())
                    })?;
                let open: i64 = connection.query_row(
                    "SELECT COUNT(*) FROM tracks WHERE status != 'done'",
                    [],
                    |row| row.get(0),
                )?;
                if usize::try_from(open).unwrap_or(usize::MAX) >= MAX_OPEN {
                    return Err(TrackError::Invalid(format!(
                        "at most {MAX_OPEN} open tracks; close some first"
                    )));
                }
                let seq: i64 = connection.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM tracks",
                    [],
                    |row| row.get(0),
                )?;
                let track = Track {
                    id: format!("t{seq}"),
                    title,
                    status: TrackStatus::WaitingMe,
                    created: now,
                    updated: now,
                    ..Track::default()
                };
                (track, true, seq)
            };
            if let Some(title) = request.title.as_deref().map(clip).filter(|t| !t.is_empty()) {
                track.title = title;
            }
            if let Some(status) = request.status {
                track.status = status;
            }
            if let Some(next) = &request.next_step {
                track.next_step = clip(next);
            }
            if let Some(links) = request.links {
                track.links = links
                    .into_iter()
                    .filter(|link| !link.url.trim().is_empty())
                    .take(MAX_LINKS)
                    .collect();
            }
            merge_sources(&mut track, sources);
            let link_keys = keys::link_keys(&track.links);
            merge_sources(&mut track, link_keys);
            if let Some(note) = &request.note {
                track.note(note, now);
            }
            let mut reply_proposed = false;
            match request.reply {
                Some(Some(reply)) if reply.is_usable() => {
                    let changed = track.open_reply().is_none_or(|open| {
                        open.draft != reply.draft.trim()
                            || open.target != reply.target.trim()
                            || open.label != reply.label.trim()
                    });
                    if changed {
                        track.reply = Some(TrackReply {
                            target: reply.target.trim().to_owned(),
                            label: reply.label.trim().to_owned(),
                            draft: reply.draft.trim().to_owned(),
                            state: ReplyState::Open,
                        });
                        reply_proposed = true;
                    }
                }
                Some(Some(_)) => {
                    return Err(TrackError::Invalid(
                        "reply needs a target and a draft".into(),
                    ));
                }
                Some(None) => track.reply = None,
                None => {}
            }
            track.updated = now;
            Self::write(connection, &track, seq)?;
            Ok(Upserted {
                track,
                created,
                reply_proposed,
            })
        })
    }

    pub fn note(&self, id: &str, text: &str, now: i64) -> Result<Track, TrackError> {
        if text.trim().is_empty() {
            return Err(TrackError::Invalid("note must not be empty".into()));
        }
        self.update(id, now, |track| track.note(text, now))
    }

    pub fn close(&self, id: &str, note: Option<&str>, now: i64) -> Result<Track, TrackError> {
        self.update(id, now, |track| {
            track.status = TrackStatus::Done;
            if let Some(note) = note {
                track.note(note, now);
            }
        })
    }

    pub fn set_reply_state(
        &self,
        id: &str,
        state: ReplyState,
        now: i64,
    ) -> Result<Option<Track>, TrackError> {
        let track = self.get(id)?;
        if track.open_reply().is_none() {
            return Ok(None);
        }
        self.update(id, now, |track| {
            if let Some(reply) = &mut track.reply {
                reply.state = state;
            }
        })
        .map(Some)
    }

    pub fn reopen_reply(&self, id: &str, now: i64) -> Result<Track, TrackError> {
        self.update(id, now, |track| {
            if let Some(reply) = &mut track.reply {
                reply.state = ReplyState::Open;
            }
        })
    }

    pub fn set_draft(&self, id: &str, draft: &str, now: i64) -> Result<Option<Track>, TrackError> {
        let track = self.get(id)?;
        if track.open_reply().is_none() || draft.trim().is_empty() {
            return Ok(None);
        }
        self.update(id, now, |track| {
            if let Some(reply) = &mut track.reply {
                draft.trim().clone_into(&mut reply.draft);
            }
        })
        .map(Some)
    }

    fn update(
        &self,
        id: &str,
        now: i64,
        change: impl FnOnce(&mut Track),
    ) -> Result<Track, TrackError> {
        self.locked(|connection| {
            let mut track = Self::read(connection, id)?;
            let seq: i64 = connection.query_row(
                "SELECT seq FROM tracks WHERE id = ?1",
                params![track.id],
                |row| row.get(0),
            )?;
            change(&mut track);
            track.updated = now;
            Self::write(connection, &track, seq)?;
            Ok(track)
        })
    }

    pub fn bind_card(&self, message: i64, track: &str) -> Result<(), TrackError> {
        self.lock().execute(
            "INSERT INTO track_cards (message, track) VALUES (?1, ?2)
             ON CONFLICT (message) DO UPDATE SET track = ?2",
            params![message, track],
        )?;
        Ok(())
    }

    #[must_use]
    pub fn card(&self, message: i64) -> Option<String> {
        self.lock()
            .query_row(
                "SELECT track FROM track_cards WHERE message = ?1",
                params![message],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    #[must_use]
    pub fn edit_card(&self, message: i64) -> Option<i64> {
        self.lock()
            .query_row(
                "SELECT card FROM track_edits WHERE message = ?1",
                params![message],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn begin_edit(&self, card: i64, prompt: i64) -> Result<(), TrackError> {
        self.locked(|connection| {
            for message in [card, prompt] {
                connection.execute(
                    "INSERT INTO track_edits (message, card) VALUES (?1, ?2)
                     ON CONFLICT (message) DO UPDATE SET card = ?2",
                    params![message, card],
                )?;
            }
            Ok(())
        })
    }

    pub fn offer_worker(&self, track: &str) -> Result<Option<String>, TrackError> {
        let press = uuid::Uuid::new_v4().simple().to_string();
        self.locked(|connection| {
            if Self::active_in(connection, track)?.is_some() {
                return Ok(None);
            }
            connection.execute(
                "UPDATE track_workers SET state = 'dropped' WHERE track = ?1 AND state = 'offered'",
                params![track],
            )?;
            connection.execute(
                "INSERT INTO track_workers (press, track, state) VALUES (?1, ?2, 'offered')",
                params![press, track],
            )?;
            Ok(Some(press.clone()))
        })
    }

    pub fn drop_worker(&self, track: &str) -> Result<bool, TrackError> {
        self.locked(|connection| {
            Ok(connection.execute(
                "UPDATE track_workers SET state = 'dropped' WHERE track = ?1 AND state = 'offered'",
                params![track],
            )? > 0)
        })
    }

    pub fn claim_worker(&self, track: &str) -> Result<Option<String>, TrackError> {
        self.locked(|connection| {
            if Self::active_in(connection, track)?.is_some() {
                return Ok(None);
            }
            let press: Option<String> = connection
                .query_row(
                    "SELECT press FROM track_workers WHERE track = ?1 AND state = 'offered'",
                    params![track],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(press) = press else {
                return Ok(None);
            };
            let claimed = connection.execute(
                "UPDATE track_workers SET state = 'starting', backend = ?2
                 WHERE press = ?1 AND state = 'offered'",
                params![press, BACKEND],
            )?;
            Ok((claimed == 1).then_some(press))
        })
    }

    pub fn note_launch(&self, press: &str, launch: &StartWork) -> Result<(), TrackError> {
        let launch = serde_json::to_string(launch)?;
        self.locked(|connection| {
            connection.execute(
                "UPDATE track_workers SET launch = ?2 WHERE press = ?1",
                params![press, launch],
            )?;
            Ok(())
        })
    }

    pub fn finish_worker(&self, press: &str, thread: Option<&str>) -> Result<(), TrackError> {
        self.locked(|connection| {
            connection.execute(
                "UPDATE track_workers SET state = ?2, thread = ?3, launch = NULL WHERE press = ?1",
                params![
                    press,
                    if thread.is_some() {
                        WorkerState::Running.as_str()
                    } else {
                        WorkerState::Failed.as_str()
                    },
                    thread
                ],
            )?;
            Ok(())
        })
    }

    pub fn update_worker(&self, worker: &Worker) -> Result<(), TrackError> {
        self.locked(|connection| {
            connection.execute(
                "UPDATE track_workers SET state = ?2, cursor = ?3, handled = ?4 WHERE press = ?1",
                params![
                    worker.press,
                    worker.state.as_str(),
                    worker.cursor,
                    worker.handled
                ],
            )?;
            Ok(())
        })
    }

    fn worker_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Worker> {
        let state: String = row.get(2)?;
        Ok(Worker {
            press: row.get(0)?,
            track: row.get(1)?,
            state: WorkerState::parse(&state),
            thread: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            cursor: row.get(4)?,
            handled: row.get(5)?,
            launch: row
                .get::<_, Option<String>>(6)?
                .and_then(|launch| serde_json::from_str(&launch).ok()),
        })
    }

    fn active_in(connection: &Connection, track: &str) -> Result<Option<Worker>, TrackError> {
        Ok(connection
            .query_row(
                &format!(
                    "SELECT {WORKER_COLUMNS} FROM track_workers
                     WHERE track = ?1 AND state IN ('starting', 'running', 'asking', 'blocked')
                     ORDER BY rowid DESC LIMIT 1"
                ),
                params![track],
                Self::worker_of,
            )
            .optional()?)
    }

    pub fn end_foreign_workers(&self) -> Result<Vec<String>, TrackError> {
        self.locked(|connection| {
            let mut statement = connection.prepare(
                "UPDATE track_workers SET state = ?2
                 WHERE backend <> ?1 AND state IN ('starting', 'running', 'asking', 'blocked')
                 RETURNING track",
            )?;
            let ended = statement
                .query_map(params![BACKEND, WorkerState::Gone.as_str()], |row| {
                    row.get(0)
                })?
                .collect::<Result<_, _>>()?;
            Ok(ended)
        })
    }

    #[must_use]
    pub fn active_worker(&self, track: &str) -> Option<Worker> {
        Self::active_in(&self.lock(), track).ok().flatten()
    }

    pub fn starting_workers(&self) -> Result<Vec<Worker>, TrackError> {
        self.workers_where("state = 'starting'")
    }

    pub fn watched_workers(&self) -> Result<Vec<Worker>, TrackError> {
        self.workers_where("state IN ('running', 'asking', 'blocked') AND thread IS NOT NULL")
    }

    fn workers_where(&self, condition: &str) -> Result<Vec<Worker>, TrackError> {
        self.locked(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {WORKER_COLUMNS} FROM track_workers
                 WHERE {condition}"
            ))?;
            let rows = statement.query_map([], Self::worker_of)?;
            let mut workers = Vec::new();
            for row in rows {
                workers.push(row?);
            }
            Ok(workers)
        })
    }

    pub fn begin_worker_prompt(
        &self,
        card: i64,
        prompt: i64,
        action: &str,
    ) -> Result<(), TrackError> {
        self.locked(|connection| {
            for message in [card, prompt] {
                connection.execute(
                    "INSERT INTO track_worker_prompts (message, card, action) VALUES (?1, ?2, ?3)
                     ON CONFLICT (message) DO UPDATE SET card = ?2, action = ?3",
                    params![message, card, action],
                )?;
            }
            Ok(())
        })
    }

    pub fn take_worker_prompt(&self, message: i64) -> Result<Option<(i64, String)>, TrackError> {
        self.locked(|connection| {
            let found: Option<(i64, String)> = connection
                .query_row(
                    "SELECT card, action FROM track_worker_prompts WHERE message = ?1",
                    params![message],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((card, _)) = &found {
                connection.execute(
                    "DELETE FROM track_worker_prompts WHERE card = ?1",
                    params![card],
                )?;
            }
            Ok(found)
        })
    }

    pub fn take_edit(&self, message: i64) -> Result<Option<String>, TrackError> {
        self.locked(|connection| {
            let card: Option<i64> = connection
                .query_row(
                    "SELECT card FROM track_edits WHERE message = ?1",
                    params![message],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(card) = card else {
                return Ok(None);
            };
            connection.execute("DELETE FROM track_edits WHERE card = ?1", params![card])?;
            Ok(connection
                .query_row(
                    "SELECT track FROM track_cards WHERE message = ?1",
                    params![card],
                    |row| row.get(0),
                )
                .optional()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(store: &TrackStore, title: &str, source: &str) -> Track {
        store
            .upsert(
                Upsert {
                    title: Some(title.to_owned()),
                    sources: vec![source.to_owned()],
                    ..Upsert::default()
                },
                10,
            )
            .unwrap()
            .track
    }

    fn upsert_link(store: &TrackStore, title: &str, url: &str, now: i64) -> Upserted {
        store
            .upsert(
                Upsert {
                    title: Some(title.into()),
                    links: Some(vec![Link {
                        label: "source".into(),
                        url: url.into(),
                    }]),
                    ..Upsert::default()
                },
                now,
            )
            .unwrap()
    }

    #[test]
    fn same_slack_thread_link_reuses_the_open_track() {
        let store = TrackStore::in_memory().unwrap();
        let first = upsert_link(
            &store,
            "Question in channel",
            "https://example-team.slack.com/archives/C0FAKE123/p1700000000123456",
            10,
        );
        assert!(first.created);
        assert_eq!(
            first.track.sources,
            vec!["slack:C0FAKE123:1700000000.123456"]
        );
        let second = upsert_link(
            &store,
            "Question in channel again",
            "https://example-team.slack.com/archives/c0fake123/p1700000000123456?thread_ts=1700000000.123456&cid=C0FAKE123",
            20,
        );
        assert!(!second.created);
        assert_eq!(second.track.id, first.track.id);
        assert_eq!(store.list(false).unwrap().len(), 1);
    }

    #[test]
    fn jira_and_github_links_reuse_the_open_track() {
        let store = TrackStore::in_memory().unwrap();
        let jira = upsert_link(
            &store,
            "Ticket",
            "https://example.atlassian.net/browse/ABC-42",
            10,
        );
        let again = upsert_link(
            &store,
            "Ticket",
            "https://example.atlassian.net/browse/abc-42?focusedCommentId=1",
            20,
        );
        assert_eq!(again.track.id, jira.track.id);
        let pr = upsert_link(
            &store,
            "Review",
            "https://github.com/Example/Repo/pull/17",
            30,
        );
        let by_source = store
            .upsert(
                Upsert {
                    title: Some("Review".into()),
                    sources: vec!["https://github.com/example/repo/pull/17/files".into()],
                    ..Upsert::default()
                },
                40,
            )
            .unwrap();
        assert!(!by_source.created);
        assert_eq!(by_source.track.id, pr.track.id);
        assert_eq!(store.list(false).unwrap().len(), 2);
    }

    #[test]
    fn closed_track_does_not_block_a_new_one_and_id_still_updates() {
        let store = TrackStore::in_memory().unwrap();
        let url = "https://github.com/example/repo/issues/9";
        let first = upsert_link(&store, "Issue", url, 10);
        store.close(&first.track.id, None, 20).unwrap();
        let second = upsert_link(&store, "Issue again", url, 30);
        assert!(second.created);
        assert_ne!(second.track.id, first.track.id);
        let by_id = store
            .upsert(
                Upsert {
                    id: Some(first.track.id.clone()),
                    next_step: Some("check later".into()),
                    ..Upsert::default()
                },
                40,
            )
            .unwrap();
        assert!(!by_id.created);
        assert_eq!(by_id.track.id, first.track.id);
        assert_eq!(by_id.track.next_step, "check later");
    }

    #[test]
    fn startup_backfills_keys_of_stored_tracks() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let track = Track {
            id: "t1".into(),
            title: "Old".into(),
            links: vec![Link {
                label: "thread".into(),
                url: "https://example-team.slack.com/archives/C0FAKE123/p1700000000123456".into(),
            }],
            ..Track::default()
        };
        TrackStore::write(&connection, &track, 1).unwrap();
        let store = TrackStore::with(connection).unwrap();
        assert_eq!(
            store.get("t1").unwrap().sources,
            vec!["slack:C0FAKE123:1700000000.123456"]
        );
        assert_eq!(
            store
                .find_open_by_source(
                    "https://example-team.slack.com/archives/C0FAKE123/p1700000000123456"
                )
                .unwrap()
                .unwrap()
                .id,
            "t1"
        );
    }

    #[test]
    fn tracks_are_created_updated_and_deduplicated_by_source() {
        let store = TrackStore::in_memory().unwrap();
        let first = create(&store, "Release review", "item-1");
        assert_eq!(first.id, "t1");
        assert_eq!(first.status, TrackStatus::WaitingMe);
        let again = store
            .upsert(
                Upsert {
                    sources: vec!["item-1".into()],
                    status: Some(TrackStatus::WaitingOthers),
                    note: Some("asked the reviewer".into()),
                    ..Upsert::default()
                },
                20,
            )
            .unwrap();
        assert!(!again.created);
        assert_eq!(again.track.id, "t1");
        assert_eq!(again.track.history[0].text, "asked the reviewer");
        let second = create(&store, "Budget", "item-2");
        assert_eq!(second.id, "t2");
        assert!(
            store
                .upsert(Upsert::default(), 30)
                .unwrap_err()
                .to_string()
                .contains("title")
        );
        store.close("t1", Some("merged"), 40).unwrap();
        assert_eq!(store.list(false).unwrap().len(), 1);
        assert_eq!(store.list(true).unwrap().len(), 2);
        assert!(store.find_open_by_source("item-1").unwrap().is_none());
        let reopened = create(&store, "Release review again", "item-1");
        assert_eq!(reopened.id, "t3");
        assert!(matches!(
            store.note("t9", "x", 50),
            Err(TrackError::Missing(_))
        ));
    }

    #[test]
    fn replies_are_proposed_once_and_close_after_a_decision() {
        let store = TrackStore::in_memory().unwrap();
        create(&store, "Question", "q");
        let reply = Reply {
            target: "thread".into(),
            draft: "Yes.".into(),
            ..Reply::default()
        };
        let proposal = Upsert {
            id: Some("t1".into()),
            reply: Some(Some(reply)),
            ..Upsert::default()
        };
        assert!(store.upsert(proposal.clone(), 20).unwrap().reply_proposed);
        assert!(!store.upsert(proposal.clone(), 21).unwrap().reply_proposed);
        let edited = store
            .set_draft("t1", "Yes, tomorrow.", 22)
            .unwrap()
            .unwrap();
        assert_eq!(edited.open_reply().unwrap().draft, "Yes, tomorrow.");
        store
            .set_reply_state("t1", ReplyState::Sent, 23)
            .unwrap()
            .unwrap();
        assert!(
            store
                .set_reply_state("t1", ReplyState::Sent, 24)
                .unwrap()
                .is_none()
        );
        assert!(store.set_draft("t1", "late", 25).unwrap().is_none());
        assert!(store.upsert(proposal, 26).unwrap().reply_proposed);
    }

    #[test]
    fn a_worker_offer_is_claimed_once_and_one_worker_runs_per_track() {
        let store = TrackStore::in_memory().unwrap();
        assert_eq!(store.claim_worker("t1").unwrap(), None);
        let first = store.offer_worker("t1").unwrap().unwrap();
        let second = store.offer_worker("t1").unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(
            store.claim_worker("t1").unwrap().as_deref(),
            Some(second.as_str())
        );
        assert_eq!(store.claim_worker("t1").unwrap(), None);
        store.finish_worker(&second, Some("thr_1")).unwrap();
        assert_eq!(store.offer_worker("t1").unwrap(), None);
        let mut worker = store.active_worker("t1").unwrap();
        assert_eq!(worker.state, WorkerState::Running);
        assert_eq!(store.watched_workers().unwrap(), vec![worker.clone()]);
        worker.state = WorkerState::Done;
        store.update_worker(&worker).unwrap();
        assert!(store.watched_workers().unwrap().is_empty());
        store.offer_worker("t1").unwrap().unwrap();
        assert!(store.drop_worker("t1").unwrap());
        assert_eq!(store.claim_worker("t1").unwrap(), None);
        store.begin_worker_prompt(100, 105, "a").unwrap();
        assert_eq!(
            store.take_worker_prompt(105).unwrap(),
            Some((100, "a".to_owned()))
        );
        assert_eq!(store.take_worker_prompt(100).unwrap(), None);
    }

    #[test]
    fn cards_and_edits_map_messages_to_tracks() {
        let store = TrackStore::in_memory().unwrap();
        create(&store, "A", "a");
        store.bind_card(100, "t1").unwrap();
        assert_eq!(store.card(100).as_deref(), Some("t1"));
        assert_eq!(store.card(101), None);
        store.begin_edit(100, 105).unwrap();
        assert_eq!(store.take_edit(105).unwrap().as_deref(), Some("t1"));
        assert_eq!(store.take_edit(100).unwrap(), None);
    }
}
