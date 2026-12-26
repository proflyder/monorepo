use std::fs::File;
use std::io;
use std::path::Path;

use windows_owner::file::{self, AccessError};

use super::{FileError, Trusted};
use crate::account::{ADMINISTRATOR, Account, own_account};

pub use windows_owner::file::sync_directory;

pub fn open_private(path: &Path) -> Result<File, FileError> {
    file::open_private(path, own(path)?).map_err(|error| refused(path, error))
}

pub fn create_private(path: &Path) -> Result<File, FileError> {
    file::create_private(path).map_err(|error| FileError::new(path, error))
}

pub fn open_append(path: &Path) -> Result<File, FileError> {
    file::open_private_at_end(path).map_err(|error| refused(path, error))
}

pub fn open_trusted(path: &Path, owner: Trusted) -> Result<File, FileError> {
    let owner = match owner {
        Trusted::Administrator => ADMINISTRATOR,
        Trusted::User(account) => account,
    };
    let parent = path.parent().unwrap_or(path);
    file::check_private_directory(parent, owner).map_err(|error| refused(parent, error))?;
    file::open_private(path, owner).map_err(|error| refused(path, error))
}

pub fn check_private_directory(path: &Path) -> Result<(), FileError> {
    file::check_private_directory(path, own(path)?).map_err(|error| refused(path, error))
}

pub fn check_shared_directory(path: &Path) -> Result<(), FileError> {
    check_private_directory(path)
}

pub fn create_private_directory(path: &Path) -> Result<(), FileError> {
    file::create_private_directory(path).map_err(|error| FileError::new(path, error))
}

fn own(path: &Path) -> Result<Account, FileError> {
    own_account().map_err(|error: io::Error| FileError::new(path, error))
}

fn refused(path: &Path, error: AccessError) -> FileError {
    match error {
        AccessError::Insecure(reason) => FileError::insecure(path, reason),
        AccessError::Io(error) => FileError::new(path, error),
    }
}
