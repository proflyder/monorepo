#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use crate::account::Account;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{} does not exist", .0.display())]
    Missing(PathBuf),
    #[error("{} already exists", .0.display())]
    Exists(PathBuf),
    #[error("{} is not protected: {}", path.display(), reason)]
    Insecure { path: PathBuf, reason: &'static str },
    #[error("{} is larger than {} bytes", path.display(), limit)]
    TooLarge { path: PathBuf, limit: u64 },
    #[error("cannot use {}: {}", path.display(), source)]
    Io { path: PathBuf, source: io::Error },
}

impl FileError {
    fn new(path: &Path, source: io::Error) -> Self {
        let path = path.to_owned();
        match source.kind() {
            io::ErrorKind::NotFound => Self::Missing(path),
            io::ErrorKind::AlreadyExists => Self::Exists(path),
            _ => Self::Io { path, source },
        }
    }

    fn insecure(path: &Path, reason: &'static str) -> Self {
        Self::Insecure {
            path: path.to_owned(),
            reason,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trusted {
    Administrator,
    User(Account),
}

pub fn read_private(path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    let file = system::open_private(path)?;
    read_limited(path, file, limit)
}

pub fn read_trusted(path: &Path, limit: u64, owner: Trusted) -> Result<Vec<u8>, FileError> {
    let file = system::open_trusted(path, owner)?;
    read_limited(path, file, limit)
}

pub fn check_private_directory(path: &Path) -> Result<(), FileError> {
    system::check_private_directory(path)
}

pub fn check_shared_directory(path: &Path) -> Result<(), FileError> {
    system::check_shared_directory(path)
}

pub fn create_private_directory(path: &Path) -> Result<(), FileError> {
    system::create_private_directory(path)?;
    sync_parent(path)
}

pub fn create_private(path: &Path, content: &[u8]) -> Result<(), FileError> {
    let file = system::create_private(path)?;
    write_synced(path, file, content)?;
    sync_parent(path)
}

pub fn replace_private(path: &Path, content: &[u8]) -> Result<(), FileError> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let staged = path.with_file_name(name);
    match std::fs::remove_file(&staged) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(FileError::new(&staged, error));
        }
        _ => {}
    }
    let file = system::create_private(&staged)?;
    let written = write_synced(&staged, file, content)
        .and_then(|()| std::fs::rename(&staged, path).map_err(|error| FileError::new(path, error)));
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written.and_then(|()| sync_parent(path))
}

pub fn remove(path: &Path) -> Result<(), FileError> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(FileError::new(path, error)),
        _ => sync_parent(path),
    }
}

pub fn open_append(path: &Path) -> Result<File, FileError> {
    system::open_append(path)
}

pub fn sync_parent(path: &Path) -> Result<(), FileError> {
    let parent = path.parent().unwrap_or(path);
    system::sync_directory(parent).map_err(|error| FileError::new(parent, error))
}

fn read_limited(path: &Path, file: File, limit: u64) -> Result<Vec<u8>, FileError> {
    let mut content = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut content)
        .map_err(|error| FileError::new(path, error))?;
    if u64::try_from(content.len()).is_ok_and(|length| length <= limit) {
        Ok(content)
    } else {
        Err(FileError::TooLarge {
            path: path.to_owned(),
            limit,
        })
    }
}

fn write_synced(path: &Path, mut file: File, content: &[u8]) -> Result<(), FileError> {
    file.write_all(content)
        .and_then(|()| file.sync_all())
        .map_err(|error| FileError::new(path, error))
}
