use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use rustix::fs::statvfs;

use crate::process::clean;

const OSASCRIPT: &str = "/usr/bin/osascript";
const ENDS_WITHIN: Duration = Duration::from_secs(5);
const GIGABYTE: u64 = 1_000_000_000;
const LEVELS: [u64; 3] = [20, 10, 5];
const RESERVE: u64 = 5;

fn free_gigabytes(path: &Path) -> Option<u64> {
    let disk = statvfs(path).ok()?;
    Some(disk.f_bavail.saturating_mul(disk.f_frsize) / GIGABYTE)
}

#[derive(Default)]
pub struct Space {
    warned_at: Option<u64>,
}

impl Space {
    fn is_news(&mut self, free: u64) -> bool {
        if self.warned_at.is_some_and(|level| free >= level + RESERVE) {
            self.warned_at = None;
        }
        let Some(level) = LEVELS.into_iter().rev().find(|level| free < *level) else {
            return false;
        };
        let news = self.warned_at.is_none_or(|warned| level < warned);
        if news {
            self.warned_at = Some(level);
        }
        news
    }

    pub async fn look(&mut self, path: &Path) {
        let Some(free) = free_gigabytes(path) else {
            return;
        };
        if self.is_news(free) {
            notify(free).await;
        }
    }
}

async fn notify(free: u64) {
    let script = format!(
        "display notification \"{free} GB left. Agents and the hub stop when the disk is full.\" \
         with title \"The disk of this Mac is almost full\""
    );
    let mut command = tokio::process::Command::from(clean(OSASCRIPT, &["-e", &script]));
    let shown = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    let _shown = tokio::time::timeout(ENDS_WITHIN, shown).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(free: &[u64]) -> Vec<bool> {
        let mut space = Space::default();
        free.iter().map(|free| space.is_news(*free)).collect()
    }

    #[test]
    fn every_level_is_news_once() {
        assert_eq!(
            news(&[50, 20, 19, 18, 10, 9, 8, 4, 0]),
            [false, false, true, false, false, true, false, true, false]
        );
    }

    #[test]
    fn a_fall_through_all_levels_is_one_warning() {
        assert_eq!(news(&[50, 1, 0]), [false, true, false]);
    }

    #[test]
    fn a_warning_comes_back_only_after_space_was_freed() {
        assert_eq!(
            news(&[19, 21, 19, 25, 19]),
            [true, false, false, false, true]
        );
    }

    #[test]
    fn the_free_space_of_a_real_folder_is_known() {
        assert!(free_gigabytes(Path::new("/")).is_some());
        assert!(free_gigabytes(Path::new("/no/such/folder")).is_none());
    }
}
