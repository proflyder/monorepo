use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use buffa::Enumeration as _;
use home_sqlite::{Db, Migration, SqliteError};
use hub_protocol::common::SignalKind;
use rusqlite::{OptionalExtension as _, Transaction, params};

use super::needs;
use crate::clock::millis;
use crate::random;
use crate::t3::{Activity, Detail, Milestone, ThreadId, ThreadState, Topic, WaitKind};

const KEPT: Duration = Duration::from_hours(1);
const WAIT_KEPT: Duration = Duration::from_hours(30 * 24);
const MAX_QUEUED: i64 = 1024;
const MAX_SEEN: i64 = 4096;
const MAX_THREADS: i64 = 4096;

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    description: "cursors, threads, waits and the signal queue",
    statements: &[
        "CREATE TABLE cursors (topic TEXT PRIMARY KEY, cursor TEXT NOT NULL) STRICT",
        "CREATE TABLE seen (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE) STRICT",
        "CREATE TABLE threads (thread_id TEXT PRIMARY KEY, ref BLOB NOT NULL UNIQUE, revision INTEGER NOT NULL) STRICT",
        "CREATE TABLE waits (request TEXT PRIMARY KEY, thread_id TEXT NOT NULL, guessed INTEGER NOT NULL, since INTEGER NOT NULL) STRICT",
        "CREATE TABLE queue (seq INTEGER PRIMARY KEY AUTOINCREMENT, signal_id BLOB NOT NULL UNIQUE, kind INTEGER NOT NULL, ref BLOB NOT NULL, occurred INTEGER NOT NULL, queued INTEGER NOT NULL) STRICT",
    ],
}];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub queued: u64,
    pub dropped: u64,
    pub check: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedSignal {
    pub id: Vec<u8>,
    pub kind: SignalKind,
    pub reference: Vec<u8>,
    pub occurred_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Ready(QueuedSignal),
    Held(Duration),
    Empty,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub revision: i64,
    pub threads: Vec<ThreadId>,
}

pub struct SignalStore(Db);

impl std::fmt::Debug for SignalStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignalStore")
            .finish_non_exhaustive()
    }
}

impl SignalStore {
    pub fn open(path: &Path) -> Result<Self, SqliteError> {
        Db::open(path, MIGRATIONS).map(Self)
    }

    pub fn in_memory() -> Result<Self, SqliteError> {
        Db::open_in_memory(MIGRATIONS).map(Self)
    }

    async fn write<T, F>(&self, work: F) -> Result<T, SqliteError>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.0
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let result = work(&transaction)?;
                transaction.commit()?;
                Ok(result)
            })
            .await
    }

    pub async fn cursor(&self, topic: Topic) -> Result<Option<String>, SqliteError> {
        self.write(move |tx| {
            tx.query_row(
                "SELECT cursor FROM cursors WHERE topic = ?1",
                [topic.as_str()],
                |row| row.get(0),
            )
            .optional()
        })
        .await
    }

    pub async fn move_cursor(
        &self,
        topic: Topic,
        cursor: Option<String>,
    ) -> Result<(), SqliteError> {
        self.write(move |tx| set_cursor(tx, topic, cursor)).await
    }

    pub async fn apply(
        &self,
        topic: Topic,
        cursor: Option<String>,
        milestone: Milestone,
        now: i64,
    ) -> Result<Change, SqliteError> {
        self.write(move |tx| {
            if cursor.is_some() {
                set_cursor(tx, topic, cursor)?;
            }
            if !first_seen(tx, milestone.id.as_str())? {
                return Ok(Change::default());
            }
            let mut change = trim(tx, now)?;
            touch(tx, &milestone.thread)?;
            record(tx, &milestone, now, &mut change)?;
            Ok(change)
        })
        .await
    }

    pub async fn revision(&self) -> Result<i64, SqliteError> {
        self.write(last_revision).await
    }

    pub async fn differences(
        &self,
        revision: i64,
        waiting: Vec<ThreadId>,
    ) -> Result<Differences, SqliteError> {
        self.write(move |tx| {
            let waiting: BTreeSet<_> = waiting.into_iter().collect();
            let mut statement = tx.prepare("SELECT DISTINCT thread_id FROM waits")?;
            let known = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .filter_map(|id| id.map(|id| ThreadId::parse(&id)).transpose())
                .collect::<rusqlite::Result<BTreeSet<_>>>()?;
            Ok(Differences {
                revision,
                threads: waiting.symmetric_difference(&known).cloned().collect(),
            })
        })
        .await
    }

    pub async fn settle(
        &self,
        revision: i64,
        thread: ThreadId,
        state: ThreadState,
        now: i64,
    ) -> Result<Change, SqliteError> {
        self.write(move |tx| {
            let newer: Option<i64> = tx
                .query_row(
                    "SELECT revision FROM threads WHERE thread_id = ?1 AND revision > ?2",
                    params![thread.as_str(), revision],
                    |row| row.get(0),
                )
                .optional()?;
            if newer.is_some() {
                return Ok(Change::default());
            }
            let mut change = trim(tx, now)?;
            let known = waits(tx, &thread)? > 0;
            match state.waits {
                Some(kind) if !known => {
                    touch(tx, &thread)?;
                    guess(tx, &thread, now)?;
                    enqueue(tx, &thread, needs(kind), now, now, &mut change)?;
                }
                None if known => {
                    touch(tx, &thread)?;
                    tx.execute("DELETE FROM waits WHERE thread_id = ?1", [thread.as_str()])?;
                    withdraw(tx, &thread)?;
                    let kind = SignalKind::SIGNAL_KIND_RESOLVED;
                    enqueue(tx, &thread, kind, now, now, &mut change)?;
                    if matches!(state.activity, Activity::Failed | Activity::Stopped) {
                        let kind = SignalKind::SIGNAL_KIND_FAILED;
                        enqueue(tx, &thread, kind, now, now, &mut change)?;
                    }
                }
                _ => {}
            }
            Ok(change)
        })
        .await
    }

    pub async fn trim(&self, now: i64) -> Result<Change, SqliteError> {
        self.write(move |tx| trim(tx, now)).await
    }

    pub async fn next(&self, now: i64, hold: Duration) -> Result<Next, SqliteError> {
        self.write(move |tx| {
            let hold = millis(hold);
            let held = "kind IN (3, 4) AND queued <= ?1 AND queued > ?1 - ?2";
            let ready = tx
                .query_row(
                    &format!(
                        "SELECT signal_id, kind, ref, occurred FROM queue
                         WHERE NOT ({held}) ORDER BY seq LIMIT 1"
                    ),
                    [now, hold],
                    |row| {
                        Ok(QueuedSignal {
                            id: row.get(0)?,
                            kind: SignalKind::from_i32(row.get(1)?).unwrap_or_default(),
                            reference: row.get(2)?,
                            occurred_at_ms: row.get(3)?,
                        })
                    },
                )
                .optional()?;
            if let Some(signal) = ready {
                return Ok(Next::Ready(signal));
            }
            let first: Option<i64> = tx.query_row(
                &format!("SELECT MIN(queued) FROM queue WHERE {held}"),
                [now, hold],
                |row| row.get(0),
            )?;
            Ok(first.map_or(Next::Empty, |queued| {
                let left = queued.saturating_add(hold).saturating_sub(now);
                Next::Held(Duration::from_millis(u64::try_from(left).unwrap_or(0)))
            }))
        })
        .await
    }

    pub async fn delivered(&self, id: Vec<u8>) -> Result<(), SqliteError> {
        self.write(move |tx| {
            tx.execute("DELETE FROM queue WHERE signal_id = ?1", [id])
                .map(drop)
        })
        .await
    }
}

fn set_cursor(tx: &Transaction<'_>, topic: Topic, cursor: Option<String>) -> rusqlite::Result<()> {
    if let Some(cursor) = cursor {
        tx.execute(
            "INSERT INTO cursors (topic, cursor) VALUES (?1, ?2)
             ON CONFLICT (topic) DO UPDATE SET cursor = excluded.cursor",
            params![topic.as_str(), cursor],
        )?;
    } else {
        tx.execute("DELETE FROM cursors WHERE topic = ?1", [topic.as_str()])?;
    }
    Ok(())
}

fn first_seen(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<bool> {
    let inserted = tx.execute("INSERT OR IGNORE INTO seen (id) VALUES (?1)", [id])?;
    tx.execute(
        "DELETE FROM seen WHERE seq <= (SELECT MAX(seq) FROM seen) - ?1",
        [MAX_SEEN],
    )?;
    Ok(inserted > 0)
}

fn last_revision(tx: &Transaction<'_>) -> rusqlite::Result<i64> {
    tx.query_row(
        "SELECT COALESCE(MAX(revision), 0) FROM threads",
        [],
        |row| row.get(0),
    )
}

fn touch(tx: &Transaction<'_>, thread: &ThreadId) -> rusqlite::Result<()> {
    let revision = last_revision(tx)? + 1;
    tx.execute(
        "INSERT INTO threads (thread_id, ref, revision) VALUES (?1, ?2, ?3)
         ON CONFLICT (thread_id) DO UPDATE SET revision = excluded.revision",
        params![thread.as_str(), random::bytes::<16>(), revision],
    )?;
    tx.execute(
        "DELETE FROM threads WHERE revision <= ?1
         AND thread_id NOT IN (SELECT thread_id FROM waits)",
        [revision - MAX_THREADS],
    )?;
    Ok(())
}

fn waits(tx: &Transaction<'_>, thread: &ThreadId) -> rusqlite::Result<i64> {
    tx.query_row(
        "SELECT COUNT(*) FROM waits WHERE thread_id = ?1",
        [thread.as_str()],
        |row| row.get(0),
    )
}

fn guess(tx: &Transaction<'_>, thread: &ThreadId, now: i64) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO waits (request, thread_id, guessed, since) VALUES (?1, ?2, 1, ?3)",
        params![format!("thread:{}", thread.as_str()), thread.as_str(), now],
    )?;
    Ok(())
}

fn record(
    tx: &Transaction<'_>,
    milestone: &Milestone,
    now: i64,
    change: &mut Change,
) -> rusqlite::Result<()> {
    let thread = &milestone.thread;
    let occurred = milestone.occurred_at_ms;
    let fresh = now.saturating_sub(occurred) < millis(KEPT);
    match &milestone.detail {
        Detail::Completed if fresh => {
            let kind = SignalKind::SIGNAL_KIND_FINISHED;
            enqueue(tx, thread, kind, occurred, now, change)
        }
        Detail::Failed if fresh => {
            let kind = SignalKind::SIGNAL_KIND_FAILED;
            enqueue(tx, thread, kind, occurred, now, change)
        }
        Detail::Completed | Detail::Failed | Detail::Ended => Ok(()),
        Detail::Waits { request, kind } => {
            wait_begins(tx, thread, request.as_str(), *kind, occurred, now, change)
        }
        Detail::Resolved { request } => {
            wait_ends(tx, thread, request.as_str(), occurred, now, change)
        }
    }
}

fn wait_begins(
    tx: &Transaction<'_>,
    thread: &ThreadId,
    request: &str,
    kind: WaitKind,
    occurred: i64,
    now: i64,
    change: &mut Change,
) -> rusqlite::Result<()> {
    if !first_seen(tx, &format!("ended:{request}"))? {
        return Ok(());
    }
    tx.execute(
        "DELETE FROM seen WHERE id = ?1",
        [format!("ended:{request}")],
    )?;
    let announced: Option<i64> = tx
        .query_row(
            "DELETE FROM waits WHERE thread_id = ?1 AND guessed = 1 AND since >= ?2
             RETURNING since",
            params![thread.as_str(), occurred],
            |row| row.get(0),
        )
        .optional()?;
    tx.execute(
        "INSERT OR IGNORE INTO waits (request, thread_id, guessed, since) VALUES (?1, ?2, 0, ?3)",
        params![request, thread.as_str(), announced.unwrap_or(occurred)],
    )?;
    if announced.is_some() {
        return Ok(());
    }
    enqueue(tx, thread, needs(kind), occurred, now, change)
}

fn wait_ends(
    tx: &Transaction<'_>,
    thread: &ThreadId,
    request: &str,
    occurred: i64,
    now: i64,
    change: &mut Change,
) -> rusqlite::Result<()> {
    first_seen(tx, &format!("ended:{request}"))?;
    let ended = tx.execute(
        "DELETE FROM waits WHERE request = ?1 AND guessed = 0",
        [request],
    )?;
    withdraw(tx, thread)?;
    if waits(tx, thread)? > 0 {
        change.check = true;
        return Ok(());
    }
    if ended == 0 {
        return Ok(());
    }
    let kind = SignalKind::SIGNAL_KIND_RESOLVED;
    enqueue(tx, thread, kind, occurred, now, change)
}

fn withdraw(tx: &Transaction<'_>, thread: &ThreadId) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM queue WHERE kind IN (3, 4)
         AND ref = (SELECT ref FROM threads WHERE thread_id = ?1)
         AND occurred NOT IN (SELECT since FROM waits WHERE thread_id = ?1)",
        [thread.as_str()],
    )
    .map(drop)
}

fn enqueue(
    tx: &Transaction<'_>,
    thread: &ThreadId,
    kind: SignalKind,
    occurred: i64,
    now: i64,
    change: &mut Change,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO queue (signal_id, kind, ref, occurred, queued)
         SELECT ?1, ?2, ref, ?3, ?4 FROM threads WHERE thread_id = ?5",
        params![
            random::bytes::<16>(),
            kind.to_i32(),
            occurred,
            now,
            thread.as_str()
        ],
    )?;
    change.queued += 1;
    Ok(())
}

fn trim(tx: &Transaction<'_>, now: i64) -> rusqlite::Result<Change> {
    let doomed = "queued <= ?1 OR queued >= ?2
        OR seq NOT IN (SELECT seq FROM queue ORDER BY seq DESC LIMIT ?3)";
    let kept = millis(KEPT);
    let limits = params![
        now.saturating_sub(kept),
        now.saturating_add(kept),
        MAX_QUEUED - 2
    ];
    tx.execute(
        "DELETE FROM waits WHERE since <= ?1",
        [now.saturating_sub(millis(WAIT_KEPT))],
    )?;
    let forgotten = tx.execute(
        &format!(
            "DELETE FROM waits WHERE thread_id IN (
                SELECT thread_id FROM threads JOIN queue USING (ref)
                WHERE ({doomed}) AND kind IN (3, 4))"
        ),
        limits,
    )?;
    let dropped = tx.execute(&format!("DELETE FROM queue WHERE {doomed}"), limits)?;
    Ok(Change {
        queued: 0,
        dropped: u64::try_from(dropped).unwrap_or(u64::MAX),
        check: forgotten > 0,
    })
}

#[cfg(test)]
mod tests;
