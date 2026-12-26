pub mod app;
#[cfg(unix)]
pub mod assistant;
pub mod client;
#[cfg(unix)]
pub mod hostile;
pub mod local;
pub mod logs;
#[cfg(unix)]
pub mod node;
pub mod noise;
pub mod relay;
#[cfg(unix)]
pub mod usage;

use std::time::Duration;

use tokio::time::{Instant, sleep, timeout};

pub const PATIENCE: Duration = Duration::from_secs(10);
pub const CLOSING_LIMIT: Duration = Duration::from_secs(5);
pub const HOUR: u32 = 3600;
pub const CANARY: &[u8] = b"canary-5b1f-do-not-leak";

const POLL: Duration = Duration::from_millis(10);

pub async fn eventually(what: &str, limit: Duration, mut reached: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !reached().await {
        assert!(Instant::now() < deadline, "not in time: {what}");
        sleep(POLL).await;
    }
}

pub async fn in_time<T>(what: &str, work: impl Future<Output = T>) -> T {
    let done = timeout(PATIENCE, work).await;
    done.unwrap_or_else(|_| panic!("not in time: {what}"))
}

#[must_use]
pub fn contains(content: &[u8], wanted: &[u8]) -> bool {
    content.windows(wanted.len()).any(|window| window == wanted)
}

#[must_use]
pub fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    listener.local_addr().expect("address").port()
}
