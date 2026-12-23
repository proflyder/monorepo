use std::future::Future;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use home_runtime::{Supervisor, shutdown_signal};
use home_worker::Heartbeat;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
const HEARTBEAT_SLACK: Duration = Duration::from_secs(120);

#[must_use]
pub fn heartbeat_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{name}.heartbeat"))
}

#[must_use]
pub fn worker_is_alive(name: &str, max_backoff: Duration) -> bool {
    Heartbeat::is_fresh(&heartbeat_path(name), max_backoff * 2 + HEARTBEAT_SLACK)
}

#[must_use]
pub fn local_check(name: &str, max_backoff: Duration) -> ExitCode {
    if worker_is_alive(name, max_backoff) {
        ExitCode::SUCCESS
    } else {
        eprintln!("healthcheck: the worker loop has stopped");
        ExitCode::FAILURE
    }
}

pub fn spawn_worker<F>(supervisor: &Supervisor, name: &'static str, worker: F) -> CancellationToken
where
    F: Future<Output = ()> + Send + 'static,
{
    let ended = CancellationToken::new();
    let guard = ended.clone().drop_guard();
    supervisor.spawn(name, async move {
        let _guard = guard;
        worker.await;
    });
    ended
}

pub async fn until_shutdown(ended: &CancellationToken) -> anyhow::Result<()> {
    tokio::select! {
        () = shutdown_signal() => {
            info!("shutdown requested");
            Ok(())
        }
        () = ended.cancelled() => Err(anyhow::anyhow!("the worker stopped unexpectedly")),
    }
}

pub async fn stop(supervisor: &Supervisor) {
    let unfinished = supervisor.shutdown(SHUTDOWN_TIMEOUT).await;
    if !unfinished.is_empty() {
        warn!(
            ?unfinished,
            "tasks did not stop before the shutdown timeout"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_dead_worker_ends_the_process() {
        for panics in [false, true] {
            let supervisor = Supervisor::new();
            let ended = spawn_worker(&supervisor, "worker", async move {
                assert!(!panics, "worker bug");
            });
            tokio::time::timeout(Duration::from_secs(5), until_shutdown(&ended))
                .await
                .expect("the process must notice")
                .expect_err("a dead worker is an error");
        }
    }

    #[tokio::test]
    async fn a_running_worker_does_not() {
        let supervisor = Supervisor::new();
        let ended = spawn_worker(&supervisor, "worker", std::future::pending());
        assert!(
            tokio::time::timeout(Duration::from_millis(50), until_shutdown(&ended))
                .await
                .is_err()
        );
    }

    #[test]
    fn a_missing_heartbeat_is_a_dead_worker() {
        assert!(!worker_is_alive("ha-bridge-test-missing", Duration::ZERO));
    }
}
