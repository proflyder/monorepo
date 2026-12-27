use std::path::Path;
use std::time::Duration;

use home_sqlite::{Db, Migration, SqliteError};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension as _, Row, Transaction, params};

use crate::clock::millis;
use crate::t3::{Activity, ThreadId, ThreadState, WaitKind};

const FILE: &str = "tasks.db";
const DAY: Duration = Duration::from_hours(24);
const KEPT: Duration = Duration::from_hours(30 * 24);
pub const UNCERTAIN: Duration = Duration::from_mins(2);

const MIGRATIONS: &[Migration] = &[TASKS, TURNS];

const TASKS: Migration = Migration {
    version: 1,
    description: "tasks, idempotent calls and the start log",
    statements: &[
        "CREATE TABLE tasks (
            id TEXT PRIMARY KEY, client TEXT NOT NULL, alias TEXT NOT NULL, thread TEXT,
            phase INTEGER NOT NULL, revision INTEGER NOT NULL, window_from INTEGER NOT NULL,
            started_at INTEGER NOT NULL, updated_at INTEGER NOT NULL) STRICT",
        "CREATE TABLE calls (
            client TEXT NOT NULL, key TEXT NOT NULL, digest BLOB NOT NULL, task TEXT NOT NULL,
            request TEXT NOT NULL UNIQUE, session INTEGER, begun_at INTEGER NOT NULL, answered_at INTEGER,
            PRIMARY KEY (client, key)) STRICT",
        "CREATE INDEX calls_by_task ON calls (task)",
        "CREATE TABLE starts (request TEXT PRIMARY KEY, at INTEGER NOT NULL) STRICT",
    ],
};

const TURNS: Migration = Migration {
    version: 2,
    description: "the turn of tasks and calls",
    statements: &[
        "ALTER TABLE tasks ADD COLUMN turn INTEGER NOT NULL DEFAULT 1",
        "ALTER TABLE calls ADD COLUMN turn INTEGER NOT NULL DEFAULT 1",
        "UPDATE calls SET turn = (
            SELECT COUNT(*) FROM calls AS earlier
            WHERE earlier.task = calls.task AND earlier.rowid <= calls.rowid)",
        "UPDATE tasks SET turn = COALESCE((SELECT MAX(turn) FROM calls WHERE task = tasks.id), 1)",
        "CREATE INDEX tasks_by_client ON tasks (client, started_at)",
    ],
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    NeedsApproval,
    NeedsAnswer,
    Finished,
    Failed,
    Stopped,
}

impl Phase {
    const ALL: [Self; 6] = [
        Self::Running,
        Self::NeedsApproval,
        Self::NeedsAnswer,
        Self::Finished,
        Self::Failed,
        Self::Stopped,
    ];

    pub const fn is_final(self) -> bool {
        matches!(self, Self::Finished | Self::Failed | Self::Stopped)
    }

    pub const fn waits(self) -> bool {
        matches!(self, Self::NeedsApproval | Self::NeedsAnswer)
    }

    const fn code(self) -> i64 {
        match self {
            Self::Running => 0,
            Self::NeedsApproval => 1,
            Self::NeedsAnswer => 2,
            Self::Finished => 3,
            Self::Failed => 4,
            Self::Stopped => 5,
        }
    }
}

impl From<ThreadState> for Phase {
    fn from(state: ThreadState) -> Self {
        match (state.waits, state.activity) {
            (Some(WaitKind::Approval), _) => Self::NeedsApproval,
            (Some(WaitKind::Question), _) => Self::NeedsAnswer,
            (None, Activity::Running) => Self::Running,
            (None, Activity::Finished) => Self::Finished,
            (None, Activity::Failed) => Self::Failed,
            (None, Activity::Stopped) => Self::Stopped,
        }
    }
}

impl ToSql for Phase {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.code().into())
    }
}

impl FromSql for Phase {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let code = value.as_i64()?;
        Self::ALL
            .into_iter()
            .find(|phase| phase.code() == code)
            .ok_or(FromSqlError::OutOfRange(code))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub client: String,
    pub alias: String,
    pub thread: Option<ThreadId>,
    pub phase: Phase,
    pub revision: i64,
    pub turn: i64,
    pub window_from_ms: i64,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub client: String,
    pub key: String,
    pub digest: [u8; 32],
    pub task: String,
    pub request: String,
    pub turn: i64,
    pub session: Option<i64>,
    pub begun_at_ms: i64,
    pub answered_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub active: usize,
    pub starts: usize,
    pub oldest_start_ms: Option<i64>,
}

pub struct TaskStore(Db);

impl std::fmt::Debug for TaskStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("TaskStore").finish_non_exhaustive()
    }
}

impl TaskStore {
    pub fn in_folder(folder: &Path) -> Result<Self, SqliteError> {
        Self::open(&folder.join(FILE))
    }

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

    pub async fn task(&self, client: &str, id: &str) -> Result<Option<Task>, SqliteError> {
        let (client, id) = (client.to_owned(), id.to_owned());
        self.write(move |tx| {
            tx.query_row(
                "SELECT * FROM tasks WHERE id = ?1 AND client = ?2",
                [id, client],
                task,
            )
            .optional()
        })
        .await
    }

    pub async fn latest(&self, client: &str, limit: u32) -> Result<Vec<Task>, SqliteError> {
        let client = client.to_owned();
        self.write(move |tx| {
            tx.prepare(
                "SELECT * FROM tasks WHERE client = ?1 ORDER BY started_at DESC, id LIMIT ?2",
            )?
            .query_map(params![client, limit], task)?
            .collect()
        })
        .await
    }

    pub async fn active(&self) -> Result<Vec<Task>, SqliteError> {
        self.write(|tx| {
            tx.prepare("SELECT * FROM tasks WHERE phase < 3 ORDER BY started_at")?
                .query_map([], task)?
                .collect()
        })
        .await
    }

    pub async fn usage(&self, client: &str, now: i64) -> Result<Usage, SqliteError> {
        let client = client.to_owned();
        self.write(move |tx| {
            let active = tx.query_row(
                "SELECT COUNT(*) FROM tasks WHERE phase < 3 AND client = ?1",
                [&client],
                |row| row.get::<_, u32>(0),
            )?;
            let (starts, oldest_start_ms) = tx.query_row(
                "SELECT COUNT(*), MIN(at) FROM starts JOIN calls USING (request)
                 WHERE client = ?1 AND at > ?2",
                params![client, now.saturating_sub(millis(DAY))],
                |row| Ok((row.get::<_, u32>(0)?, row.get(1)?)),
            )?;
            Ok(Usage {
                active: usize::try_from(active).unwrap_or(usize::MAX),
                starts: usize::try_from(starts).unwrap_or(usize::MAX),
                oldest_start_ms,
            })
        })
        .await
    }

    pub async fn call(&self, client: &str, key: &str) -> Result<Option<Call>, SqliteError> {
        let (client, key) = (client.to_owned(), key.to_owned());
        self.write(move |tx| {
            tx.query_row(
                "SELECT * FROM calls WHERE client = ?1 AND key = ?2",
                [client, key],
                call,
            )
            .optional()
        })
        .await
    }

    pub async fn begin(
        &self,
        task: Task,
        call: Call,
        starts: bool,
        now: i64,
    ) -> Result<(), SqliteError> {
        self.write(move |tx| {
            prune(tx, now)?;
            put_task(tx, &task)?;
            tx.execute(
                "INSERT INTO calls (client, key, digest, task, request, session, begun_at, turn, answered_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL)",
                params![
                    call.client,
                    call.key,
                    call.digest,
                    call.task,
                    call.request,
                    call.session,
                    call.begun_at_ms,
                    call.turn
                ],
            )?;
            if starts {
                tx.execute(
                    "INSERT INTO starts (request, at) VALUES (?1, ?2)",
                    params![call.request, now],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn bind(&self, id: &str, thread: &ThreadId, now: i64) -> Result<(), SqliteError> {
        let (id, thread) = (id.to_owned(), thread.as_str().to_owned());
        self.write(move |tx| {
            tx.execute(
                "UPDATE tasks SET thread = ?2, revision = revision + 1 WHERE id = ?1",
                [&id, &thread],
            )?;
            answered(tx, &id, now)
        })
        .await
    }

    pub async fn answered(&self, call: &Call, now: i64) -> Result<(), SqliteError> {
        let (id, request) = (call.task.clone(), call.request.clone());
        self.write(move |tx| {
            tx.execute(
                "UPDATE tasks SET revision = revision + 1 WHERE id = ?1",
                [&id],
            )?;
            answered(tx, &request, now)
        })
        .await
    }

    pub async fn undo_start(&self, id: &str) -> Result<(), SqliteError> {
        let id = id.to_owned();
        self.write(move |tx| {
            forget_call(tx, &id)?;
            tx.execute("DELETE FROM tasks WHERE id = ?1", [&id])
                .map(drop)
        })
        .await
    }

    pub async fn undo_send(&self, call: &Call, mut before: Task) -> Result<(), SqliteError> {
        let request = call.request.clone();
        before.revision += 2;
        self.write(move |tx| {
            forget_call(tx, &request)?;
            put_task(tx, &before)
        })
        .await
    }

    pub async fn observe(
        &self,
        seen: Task,
        phase: Phase,
        updated_at_ms: i64,
        now: i64,
    ) -> Result<Task, SqliteError> {
        self.write(move |tx| {
            tx.execute(
                "UPDATE tasks SET phase = ?3, updated_at = MAX(updated_at, ?4)
                 WHERE id = ?1 AND revision = ?2 AND NOT (?3 >= 3 AND EXISTS (
                    SELECT 1 FROM calls
                    WHERE task = ?1 AND answered_at IS NULL AND begun_at > ?5))",
                params![
                    seen.id,
                    seen.revision,
                    phase,
                    updated_at_ms,
                    now.saturating_sub(millis(UNCERTAIN))
                ],
            )?;
            tx.query_row("SELECT * FROM tasks WHERE id = ?1", [&seen.id], task)
        })
        .await
    }

    pub async fn launch_session(&self, id: &str) -> Result<Option<i64>, SqliteError> {
        let id = id.to_owned();
        self.write(move |tx| {
            tx.query_row(
                "SELECT session FROM calls WHERE request = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
        })
        .await
    }

    pub async fn stopped(&self, id: &str, now: i64) -> Result<Task, SqliteError> {
        self.close(id, Phase::Stopped, now).await
    }

    pub async fn lost(&self, id: &str, now: i64) -> Result<Task, SqliteError> {
        self.close(id, Phase::Failed, now).await
    }

    async fn close(&self, id: &str, phase: Phase, now: i64) -> Result<Task, SqliteError> {
        let id = id.to_owned();
        self.write(move |tx| {
            tx.execute(
                "UPDATE tasks SET phase = ?2, updated_at = ?3, revision = revision + 1
                 WHERE id = ?1",
                params![id, phase, now],
            )?;
            tx.query_row("SELECT * FROM tasks WHERE id = ?1", [&id], task)
        })
        .await
    }
}

fn answered(tx: &Transaction<'_>, request: &str, now: i64) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE calls SET answered_at = ?2 WHERE request = ?1",
        params![request, now],
    )
    .map(drop)
}

fn forget_call(tx: &Transaction<'_>, request: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM starts WHERE request = ?1", [request])?;
    tx.execute("DELETE FROM calls WHERE request = ?1", [request])
        .map(drop)
}

fn put_task(tx: &Transaction<'_>, task: &Task) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO tasks
         (id, client, alias, thread, phase, revision, window_from, started_at, updated_at, turn)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            task.id,
            task.client,
            task.alias,
            task.thread.as_ref().map(ThreadId::as_str),
            task.phase,
            task.revision,
            task.window_from_ms,
            task.started_at_ms,
            task.updated_at_ms,
            task.turn
        ],
    )
    .map(drop)
}

fn prune(tx: &Transaction<'_>, now: i64) -> rusqlite::Result<()> {
    let old = now.saturating_sub(millis(KEPT));
    tx.execute("DELETE FROM starts WHERE at <= ?1", [old])?;
    tx.execute(
        "DELETE FROM tasks WHERE phase >= 3 AND updated_at <= ?1 AND window_from <= ?1",
        [old],
    )?;
    tx.execute(
        "DELETE FROM calls WHERE begun_at <= ?1 AND task NOT IN (SELECT id FROM tasks)",
        [old],
    )?;
    Ok(())
}

fn task(row: &Row<'_>) -> rusqlite::Result<Task> {
    let thread: Option<String> = row.get("thread")?;
    Ok(Task {
        id: row.get("id")?,
        client: row.get("client")?,
        alias: row.get("alias")?,
        thread: thread.as_deref().and_then(ThreadId::parse),
        phase: row.get("phase")?,
        revision: row.get("revision")?,
        turn: row.get("turn")?,
        window_from_ms: row.get("window_from")?,
        started_at_ms: row.get("started_at")?,
        updated_at_ms: row.get("updated_at")?,
    })
}

fn call(row: &Row<'_>) -> rusqlite::Result<Call> {
    Ok(Call {
        client: row.get("client")?,
        key: row.get("key")?,
        digest: row.get("digest")?,
        task: row.get("task")?,
        request: row.get("request")?,
        turn: row.get("turn")?,
        session: row.get("session")?,
        begun_at_ms: row.get("begun_at")?,
        answered_at_ms: row.get("answered_at")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_older_store_gets_the_turns_of_its_calls() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("tasks.db");
        let old = Db::open(&path, &[TASKS]).expect("old store");
        old.call(|connection| {
            connection.execute_batch(
                "INSERT INTO tasks VALUES
                    ('a', 'c', 'home', 't0', 3, 4, 1, 1, 9),
                    ('b', 'c', 'home', 't1', 3, 1, 1, 2, 9),
                    ('d', 'other', 'home', 't2', 3, 1, 1, 3, 9);
                 INSERT INTO calls VALUES
                    ('c', 'k1', x'00', 'a', 'r1', 1, 1, 1),
                    ('c', 'k2', x'00', 'b', 'r2', 1, 2, 2),
                    ('c', 'k3', x'00', 'a', 'r3', 1, 3, 3);",
            )
        })
        .await
        .expect("rows");
        drop(old);
        let store = TaskStore::open(&path).expect("store");
        let turns = |tasks: Vec<Task>| -> Vec<(String, i64)> {
            tasks.into_iter().map(|task| (task.id, task.turn)).collect()
        };
        let own = store.latest("c", 10).await.expect("tasks");
        assert_eq!(turns(own), [("b".to_owned(), 1), ("a".to_owned(), 2)]);
        let rest = store.latest("other", 10).await.expect("tasks");
        assert_eq!(turns(rest), [("d".to_owned(), 1)]);
    }
}
