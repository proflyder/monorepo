use std::path::PathBuf;
use std::sync::Mutex;

use hub_identity::file::{FileError, create_private, read_private, remove};

use crate::lock;

const MARKER_LIMIT: u64 = 1024;

#[derive(Debug, Default)]
struct State {
    locked: bool,
    stored: bool,
}

#[derive(Debug)]
pub struct NodeLock {
    path: PathBuf,
    state: Mutex<State>,
}

impl NodeLock {
    #[must_use]
    pub fn load(path: PathBuf) -> Self {
        let absent = matches!(
            read_private(&path, MARKER_LIMIT),
            Err(FileError::Missing(_))
        );
        Self {
            path,
            state: Mutex::new(State {
                locked: !absent,
                stored: !absent,
            }),
        }
    }

    #[must_use]
    pub fn is_locked(&self) -> bool {
        lock(&self.state).locked
    }

    pub fn engage(&self) -> Result<(), FileError> {
        lock(&self.state).locked = true;
        self.store_pending()
    }

    pub fn store_pending(&self) -> Result<(), FileError> {
        let mut state = lock(&self.state);
        let result = if state.locked && !state.stored {
            create_private(&self.path, b"locked\n")
        } else {
            Ok(())
        };
        state.stored |= state.locked && matches!(result, Ok(()) | Err(FileError::Exists(_)));
        let stored = state.stored || !state.locked;
        drop(state);
        if stored { Ok(()) } else { result }
    }

    pub fn release(&self) -> Result<(), FileError> {
        let mut state = lock(&self.state);
        remove(&self.path)?;
        *state = State::default();
        drop(state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_survives_a_restart_until_it_is_released() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("locked");
        let lock = NodeLock::load(path.clone());
        assert!(!lock.is_locked());
        lock.engage().expect("stored");
        lock.engage().expect("repeated");
        assert!(NodeLock::load(path.clone()).is_locked());
        lock.release().expect("released");
        assert!(!lock.is_locked());
        assert!(!NodeLock::load(path).is_locked());
    }

    #[test]
    fn an_unreadable_marker_means_locked() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("locked");
        std::fs::create_dir(&path).expect("directory in place of the marker");
        assert!(NodeLock::load(path).is_locked());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_that_cannot_be_stored_holds_and_is_stored_later() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("locked");
        let lock = NodeLock::load(path.clone());
        let set_mode = |mode| {
            use std::os::unix::fs::PermissionsExt as _;

            std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(mode))
                .expect("mode");
        };
        set_mode(0o500);
        assert!(lock.engage().is_err());
        assert!(lock.is_locked());
        set_mode(0o700);
        lock.store_pending().expect("stored");
        assert!(NodeLock::load(path).is_locked());
    }
}
