use std::fs::File;
use std::io;
use std::path::Path;

use super::{FileError, Trusted};

fn refused(path: &Path) -> FileError {
    FileError::new(path, io::ErrorKind::Unsupported.into())
}

pub fn open_private(path: &Path) -> Result<File, FileError> {
    Err(refused(path))
}

pub fn create_private(path: &Path) -> Result<File, FileError> {
    Err(refused(path))
}

pub fn open_append(path: &Path) -> Result<File, FileError> {
    Err(refused(path))
}

pub fn open_trusted(path: &Path, _owner: Trusted) -> Result<File, FileError> {
    Err(refused(path))
}

pub fn check_private_directory(path: &Path) -> Result<(), FileError> {
    Err(refused(path))
}

pub fn check_shared_directory(path: &Path) -> Result<(), FileError> {
    Err(refused(path))
}

pub fn create_private_directory(path: &Path) -> Result<(), FileError> {
    Err(refused(path))
}

pub fn sync_directory(_path: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
