use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use hub_testing::ManualClock;

use super::*;
use crate::auth::IssuedToken;

const DAY: Duration = Duration::from_hours(24);

#[derive(Default)]
struct Server {
    issued: AtomicU32,
    failures: AtomicU32,
    revoked: Mutex<Vec<String>>,
}

impl SignIn for Arc<Server> {
    async fn sign_in(&self) -> Result<IssuedToken, SignInError> {
        if self.failures.load(Ordering::SeqCst) > 0 {
            self.failures.fetch_sub(1, Ordering::SeqCst);
            return Err(SignInError::Pairing);
        }
        let number = self.issued.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(IssuedToken {
            token: Token::new(format!("token-{number}")),
            lifetime_s: 30 * 24 * 3600,
        })
    }

    async fn revoke(&self, token: &Token) -> Result<(), SignInError> {
        let mut revoked = self.revoked.lock().expect("lock");
        revoked.push(token.expose().to_owned());
        drop(revoked);
        Ok(())
    }
}

#[derive(Default)]
struct Memory {
    record: Mutex<Option<TokenRecord>>,
    full: AtomicBool,
}

impl TokenStore for Arc<Memory> {
    fn load(&self) -> std::io::Result<Option<TokenRecord>> {
        Ok(self.record.lock().expect("lock").clone())
    }

    fn save(&self, record: &TokenRecord) -> std::io::Result<()> {
        if self.full.load(Ordering::SeqCst) {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        *self.record.lock().expect("lock") = Some(record.clone());
        Ok(())
    }
}

struct Fixture {
    server: Arc<Server>,
    memory: Arc<Memory>,
    clock: Arc<ManualClock>,
}

struct SharedClock(Arc<ManualClock>);

impl Clock for SharedClock {
    fn boot_time(&self) -> hub_protocol::port::BootTime {
        self.0.boot_time()
    }

    fn wall_time(&self) -> std::time::SystemTime {
        self.0.wall_time()
    }
}

impl Fixture {
    fn new() -> Self {
        let clock = Arc::new(ManualClock::default());
        clock.advance(DAY);
        Self {
            server: Arc::default(),
            memory: Arc::default(),
            clock,
        }
    }

    fn start(&self) -> TokenHandle {
        let (keeper, handle) = TokenKeeper::new(
            Arc::clone(&self.server),
            Arc::clone(&self.memory),
            SharedClock(Arc::clone(&self.clock)),
            Metrics::new(),
        );
        tokio::spawn(keeper.run());
        handle
    }
}

async fn token(handle: &TokenHandle, expected: &str) -> i64 {
    let mut current = handle.subscribe();
    let found = current
        .wait_for(|token| {
            token
                .as_ref()
                .is_some_and(|token| token.secret.expose() == expected)
        })
        .await
        .expect("keeper runs");
    found.as_ref().expect("token").session
}

#[tokio::test(start_paused = true)]
async fn a_token_is_renewed_weekly_and_the_old_one_is_revoked_later() {
    let fixture = Fixture::new();
    let handle = fixture.start();
    token(&handle, "token-1").await;
    fixture.clock.advance(6 * DAY);
    tokio::time::sleep(TICK * 2).await;
    token(&handle, "token-1").await;
    fixture.clock.advance(DAY);
    token(&handle, "token-2").await;
    tokio::time::sleep(TICK * 2).await;
    assert!(fixture.server.revoked.lock().expect("lock").is_empty());
    fixture.clock.advance(REVOKE_AFTER);
    tokio::time::sleep(TICK * 2).await;
    assert_eq!(*fixture.server.revoked.lock().expect("lock"), ["token-1"]);
    let record = fixture.memory.load().expect("load").expect("record");
    assert!(record.to_revoke.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_stored_token_survives_a_restart_until_it_is_rejected() {
    let fixture = Fixture::new();
    token(&fixture.start(), "token-1").await;
    let handle = fixture.start();
    let session = token(&handle, "token-1").await;
    handle.reject(session - 1);
    tokio::time::sleep(TICK).await;
    assert_eq!(fixture.server.issued.load(Ordering::SeqCst), 1);
    handle.reject(session);
    assert!(token(&handle, "token-2").await > session);
}

#[tokio::test(start_paused = true)]
async fn failed_renewals_keep_the_working_token() {
    let fixture = Fixture::new();
    let handle = fixture.start();
    token(&handle, "token-1").await;
    fixture.server.failures.store(3, Ordering::SeqCst);
    fixture.clock.advance(8 * DAY);
    tokio::time::sleep(TICK + Duration::from_secs(1)).await;
    token(&handle, "token-1").await;
    token(&handle, "token-2").await;
}

#[tokio::test(start_paused = true)]
async fn a_token_that_cannot_be_stored_is_revoked_and_not_used() {
    let fixture = Fixture::new();
    fixture.memory.full.store(true, Ordering::SeqCst);
    let handle = fixture.start();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(handle.current().is_none());
    assert_eq!(*fixture.server.revoked.lock().expect("lock"), ["token-1"]);
    fixture.memory.full.store(false, Ordering::SeqCst);
    token(&handle, "token-2").await;
}

#[tokio::test(start_paused = true)]
async fn an_expired_token_is_never_published() {
    let fixture = Fixture::new();
    token(&fixture.start(), "token-1").await;
    fixture.clock.advance(31 * DAY);
    fixture.server.failures.store(1, Ordering::SeqCst);
    let handle = fixture.start();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(handle.current().is_none());
    token(&handle, "token-2").await;
}
