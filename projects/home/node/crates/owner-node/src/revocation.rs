use std::time::{Duration, SystemTime, UNIX_EPOCH};

use android_attestation::RevocationList;
use anyhow::Context;
use node_release::revocations;
use node_release::root::Root;

use crate::layout::{REVOCATION_PLACES, REVOCATIONS, REVOCATIONS_LOCK};
use crate::process::Local;
use crate::record::open_lock;

const REFRESH: Duration = Duration::from_secs(12 * 60 * 60);
const RETRY: Duration = Duration::from_secs(10 * 60);
const LOOK: Duration = Duration::from_secs(60);

pub fn fetch(root: &Root) -> anyhow::Result<usize> {
    let lock = open_lock(root, REVOCATIONS_LOCK)?;
    lock.lock()?;
    revocations::fetch(root, REVOCATION_PLACES, &Local, SystemTime::now())
}

pub async fn keep(root: &Root) -> anyhow::Result<()> {
    loop {
        let pause = match fetch(root) {
            Ok(count) => {
                println!("{count} revoked keys are listed");
                REFRESH
            }
            Err(error) => {
                eprintln!("{error:#}");
                RETRY
            }
        };
        wait(SystemTime::now(), pause).await;
    }
}

async fn wait(since: SystemTime, pause: Duration) {
    while since.elapsed().is_ok_and(|passed| passed < pause) {
        tokio::time::sleep(LOOK.min(pause)).await;
    }
}

pub fn fresh(root: &Root, now: SystemTime) -> anyhow::Result<usize> {
    let text = std::fs::read(root.path(REVOCATIONS)).context("there is no list")?;
    let list = RevocationList::from_stored(&text)?;
    list.check_age(now.duration_since(UNIX_EPOCH)?.as_secs())?;
    Ok(list.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_wait_follows_the_wall_clock_that_runs_in_sleep() {
        let long_ago = SystemTime::now() - REFRESH;
        wait(long_ago, REFRESH).await;
        wait(SystemTime::now(), Duration::from_millis(5)).await;
    }
}
