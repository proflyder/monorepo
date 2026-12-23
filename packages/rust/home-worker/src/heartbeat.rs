use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

const WRITE_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct Heartbeat {
    path: PathBuf,
    written: Mutex<Option<Instant>>,
}

impl Heartbeat {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            written: Mutex::new(None),
        }
    }

    pub fn beat(&self) {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if written.is_some_and(|at| at.elapsed() < WRITE_INTERVAL) {
            return;
        }
        *written = Some(Instant::now());
        drop(written);
        if let Err(error) = std::fs::write(&self.path, b"") {
            tracing::warn!(%error, path = %self.path.display(), "heartbeat write failed");
        }
    }

    #[must_use]
    pub fn is_fresh(path: &Path, max_age: Duration) -> bool {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| {
                SystemTime::now()
                    .duration_since(modified)
                    .map_or(true, |age| age <= max_age)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_makes_the_file_fresh_until_it_ages() {
        let path = std::env::temp_dir().join(format!("home-worker-beat-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(!Heartbeat::is_fresh(&path, Duration::from_secs(60)));
        Heartbeat::new(&path).beat();
        assert!(Heartbeat::is_fresh(&path, Duration::from_secs(60)));
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now() - Duration::from_secs(120)))
            .expect("age the file");
        assert!(!Heartbeat::is_fresh(&path, Duration::from_secs(60)));
        std::fs::remove_file(&path).expect("remove");
    }
}
