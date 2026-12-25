use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use home_sqlite::{Db, Migration, SqliteError};
use hub_identity::join::VerifiedJoin;
use hub_protocol::key::{KeyDigest, NodeId};
use rusqlite::{Connection, params};

pub const TOKEN_LIFETIME: Duration = Duration::from_secs(600);
const MAX_OPEN_TOKENS: i64 = 64;

const V1: &[&str] = &[
    "CREATE TABLE nodes (
        node_id TEXT PRIMARY KEY,
        tunnel_key BLOB NOT NULL UNIQUE,
        joined_unix INTEGER NOT NULL,
        seen_unix INTEGER NOT NULL
    ) STRICT",
    "CREATE TABLE join_tokens (
        token_sha256 BLOB PRIMARY KEY,
        expires_unix INTEGER NOT NULL
    ) STRICT",
];

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    description: "nodes and join tokens",
    statements: V1,
}];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinOutcome {
    Joined,
    TokenRefused,
    NodeLimit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRecord {
    pub node: String,
    pub joined_unix: i64,
    pub seen_unix: i64,
}

pub struct Store {
    db: Db,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, SqliteError> {
        Db::open(path, MIGRATIONS).map(|db| Self { db })
    }

    pub fn open_in_memory() -> Result<Self, SqliteError> {
        Db::open_in_memory(MIGRATIONS).map(|db| Self { db })
    }

    pub async fn ping(&self) -> Result<(), SqliteError> {
        self.db.ping().await
    }

    pub async fn add_token(
        &self,
        token_sha256: [u8; 32],
        now: SystemTime,
    ) -> Result<bool, SqliteError> {
        let (now, expires) = (unix(now), unix(now + TOKEN_LIFETIME));
        self.db
            .call(move |connection| {
                let transaction = connection.transaction()?;
                transaction.execute("DELETE FROM join_tokens WHERE expires_unix <= ?1", [now])?;
                let added = transaction.execute(
                    "INSERT INTO join_tokens(token_sha256, expires_unix)
                     SELECT ?1, ?2 WHERE (SELECT count(*) FROM join_tokens) < ?3",
                    params![token_sha256, expires, MAX_OPEN_TOKENS],
                )?;
                transaction.commit()?;
                Ok(added == 1)
            })
            .await
    }

    pub async fn is_registered(
        &self,
        node: &NodeId,
        tunnel_key: KeyDigest,
    ) -> Result<bool, SqliteError> {
        let node = node.to_string();
        self.db
            .call(move |connection| {
                connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM nodes WHERE node_id = ?1 AND tunnel_key = ?2)",
                    params![node, tunnel_key.as_bytes()],
                    |row| row.get(0),
                )
            })
            .await
    }

    pub async fn join(
        &self,
        join: VerifiedJoin,
        tunnel_key: KeyDigest,
        max_nodes: u32,
        now: SystemTime,
    ) -> Result<JoinOutcome, SqliteError> {
        let now = unix(now);
        self.db
            .call(move |connection| {
                let transaction = connection.transaction()?;
                let live = transaction.execute(
                    "DELETE FROM join_tokens WHERE token_sha256 = ?1 AND expires_unix > ?2",
                    params![join.token_sha256, now],
                )?;
                if live == 0 {
                    return Ok(JoinOutcome::TokenRefused);
                }
                transaction.execute(
                    "DELETE FROM nodes WHERE node_id = ?1 OR tunnel_key = ?2",
                    params![join.node.as_str(), tunnel_key.as_bytes()],
                )?;
                if count_nodes(&transaction)? >= i64::from(max_nodes) {
                    return Ok(JoinOutcome::NodeLimit);
                }
                transaction.execute(
                    "INSERT INTO nodes(node_id, tunnel_key, joined_unix, seen_unix)
                     VALUES (?1, ?2, ?3, ?3)",
                    params![join.node.as_str(), tunnel_key.as_bytes(), now],
                )?;
                transaction.commit()?;
                Ok(JoinOutcome::Joined)
            })
            .await
    }

    pub async fn seen(&self, node: &NodeId, now: SystemTime) -> Result<(), SqliteError> {
        let (node, now) = (node.to_string(), unix(now));
        self.db
            .call(move |connection| {
                connection
                    .execute(
                        "UPDATE nodes SET seen_unix = ?2 WHERE node_id = ?1",
                        params![node, now],
                    )
                    .map(drop)
            })
            .await
    }

    pub async fn nodes(&self) -> Result<Vec<NodeRecord>, SqliteError> {
        self.db
            .call(|connection| {
                connection
                    .prepare("SELECT node_id, joined_unix, seen_unix FROM nodes ORDER BY node_id")?
                    .query_map([], |row| {
                        Ok(NodeRecord {
                            node: row.get(0)?,
                            joined_unix: row.get(1)?,
                            seen_unix: row.get(2)?,
                        })
                    })?
                    .collect()
            })
            .await
    }

    pub async fn remove(&self, node: &NodeId) -> Result<bool, SqliteError> {
        let node = node.to_string();
        self.db
            .call(move |connection| {
                connection
                    .execute("DELETE FROM nodes WHERE node_id = ?1", [node])
                    .map(|removed| removed == 1)
            })
            .await
    }
}

fn count_nodes(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row("SELECT count(*) FROM nodes", [], |row| row.get(0))
}

fn unix(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use hub_identity::signer::Signer as _;
    use hub_testing::signer;

    use super::*;

    const TOKEN: [u8; 32] = [1; 32];

    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn join(seed: u8, token_sha256: [u8; 32]) -> (VerifiedJoin, KeyDigest) {
        let verified = VerifiedJoin {
            node: NodeId::from(signer(seed).public_key().digest()),
            token_sha256,
        };
        (verified, signer(seed + 100).public_key().digest())
    }

    async fn attempt(store: &Store, seed: u8, max_nodes: u32, at: SystemTime) -> JoinOutcome {
        let (verified, tunnel_key) = join(seed, TOKEN);
        store
            .join(verified, tunnel_key, max_nodes, at)
            .await
            .expect("store")
    }

    #[tokio::test]
    async fn a_token_admits_one_node_once() {
        let store = Store::open_in_memory().expect("store");
        assert_eq!(
            attempt(&store, 1, 8, now()).await,
            JoinOutcome::TokenRefused
        );
        assert!(store.add_token(TOKEN, now()).await.expect("token"));
        assert_eq!(attempt(&store, 1, 8, now()).await, JoinOutcome::Joined);
        assert_eq!(
            attempt(&store, 2, 8, now()).await,
            JoinOutcome::TokenRefused
        );
        let (verified, tunnel_key) = join(1, TOKEN);
        let registered = store.is_registered(&verified.node, tunnel_key).await;
        assert!(registered.expect("store"));
        let foreign = store.is_registered(&verified.node, join(2, TOKEN).1).await;
        assert!(!foreign.expect("store"));
    }

    #[tokio::test]
    async fn a_token_expires_after_ten_minutes() {
        let store = Store::open_in_memory().expect("store");
        store.add_token(TOKEN, now()).await.expect("token");
        let late = now() + TOKEN_LIFETIME;
        assert_eq!(attempt(&store, 1, 8, late).await, JoinOutcome::TokenRefused);
        let last = late - Duration::from_secs(1);
        assert_eq!(attempt(&store, 1, 8, last).await, JoinOutcome::Joined);
    }

    #[tokio::test]
    async fn the_node_limit_leaves_the_token_and_the_nodes_alone() {
        let store = Store::open_in_memory().expect("store");
        store.add_token(TOKEN, now()).await.expect("token");
        assert_eq!(attempt(&store, 1, 1, now()).await, JoinOutcome::Joined);
        store.add_token(TOKEN, now()).await.expect("token");
        assert_eq!(attempt(&store, 2, 1, now()).await, JoinOutcome::NodeLimit);
        assert_eq!(attempt(&store, 1, 1, now()).await, JoinOutcome::Joined);
        assert_eq!(store.nodes().await.expect("nodes").len(), 1);
    }

    #[tokio::test]
    async fn open_tokens_are_bounded_and_nodes_survive_a_restart() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("relay.db");
        let store = Store::open(&path).expect("store");
        for index in 0..64 {
            assert!(store.add_token([index; 32], now()).await.expect("token"));
        }
        assert!(!store.add_token([99; 32], now()).await.expect("token"));
        assert_eq!(attempt(&store, 1, 8, now()).await, JoinOutcome::Joined);
        drop(store);
        let store = Store::open(&path).expect("store");
        let (verified, tunnel_key) = join(1, TOKEN);
        assert!(
            store
                .is_registered(&verified.node, tunnel_key)
                .await
                .expect("store")
        );
        assert!(store.remove(&verified.node).await.expect("store"));
        assert!(
            !store
                .is_registered(&verified.node, tunnel_key)
                .await
                .expect("store")
        );
    }
}
