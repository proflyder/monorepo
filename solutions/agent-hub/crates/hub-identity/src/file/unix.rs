use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;

use rustix::fs::OFlags;

use super::{FileError, Trusted};

const PRIVATE_FILE_MODE: u32 = 0o600;
const PRIVATE_DIRECTORY_MODE: u32 = 0o700;
const OTHERS_ANY: u32 = 0o077;
const OTHERS_WRITE: u32 = 0o022;
const GROUP_WRITE: u32 = 0o020;
const WORLD_WRITE: u32 = 0o002;
const ADMINISTRATOR_UID: u32 = 0;

pub fn open_private(path: &Path) -> Result<File, FileError> {
    let file = open(path, OpenOptions::new().read(true))?;
    check_private(path, &file)?;
    Ok(file)
}

pub fn create_private(path: &Path) -> Result<File, FileError> {
    open(path, OpenOptions::new().write(true).create_new(true))
}

pub fn open_append(path: &Path) -> Result<File, FileError> {
    let file = open(
        path,
        OpenOptions::new().read(true).append(true).create(true),
    )?;
    check_private(path, &file)?;
    Ok(file)
}

pub fn open_trusted(path: &Path, owner: Trusted) -> Result<File, FileError> {
    let owner = match owner {
        Trusted::Administrator => ADMINISTRATOR_UID,
        Trusted::User(uid) => uid,
    };
    let parent = path.parent().unwrap_or(path);
    let directory =
        std::fs::symlink_metadata(parent).map_err(|error| FileError::new(parent, error))?;
    if !directory.is_dir() {
        return Err(FileError::insecure(parent, "not a directory"));
    }
    check_writers(parent, &directory, owner)?;
    let file = open(path, OpenOptions::new().read(true))?;
    let metadata = regular(path, &file)?;
    check_writers(path, &metadata, owner)?;
    Ok(file)
}

pub fn check_private_directory(path: &Path) -> Result<(), FileError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| FileError::new(path, error))?;
    if !metadata.is_dir() {
        return Err(FileError::insecure(path, "not a directory"));
    }
    check_owner(path, &metadata, rustix::process::geteuid().as_raw())?;
    if metadata.mode() & OTHERS_WRITE != 0 {
        return Err(FileError::insecure(path, "other accounts may write to it"));
    }
    Ok(())
}

pub fn check_shared_directory(path: &Path) -> Result<(), FileError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| FileError::new(path, error))?;
    if !metadata.is_dir() {
        return Err(FileError::insecure(path, "not a directory"));
    }
    if metadata.uid() != ADMINISTRATOR_UID {
        check_owner(path, &metadata, rustix::process::geteuid().as_raw())?;
    }
    if metadata.mode() & WORLD_WRITE != 0 {
        return Err(FileError::insecure(path, "every account may write to it"));
    }
    let own_group = metadata.gid() == rustix::process::getegid().as_raw();
    if metadata.mode() & GROUP_WRITE != 0 && !own_group {
        return Err(FileError::insecure(path, "a foreign group may write to it"));
    }
    Ok(())
}

pub fn create_private_directory(path: &Path) -> Result<(), FileError> {
    DirBuilder::new()
        .mode(PRIVATE_DIRECTORY_MODE)
        .create(path)
        .map_err(|error| FileError::new(path, error))
}

pub fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn open(path: &Path, options: &mut OpenOptions) -> Result<File, FileError> {
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits();
    options
        .mode(PRIVATE_FILE_MODE)
        .custom_flags(flags.cast_signed())
        .open(path)
        .map_err(|error| FileError::new(path, error))
}

fn regular(path: &Path, file: &File) -> Result<Metadata, FileError> {
    let metadata = file
        .metadata()
        .map_err(|error| FileError::new(path, error))?;
    if metadata.is_file() {
        Ok(metadata)
    } else {
        Err(FileError::insecure(path, "not a regular file"))
    }
}

fn check_private(path: &Path, file: &File) -> Result<(), FileError> {
    let metadata = regular(path, file)?;
    check_owner(path, &metadata, rustix::process::geteuid().as_raw())?;
    if metadata.mode() & OTHERS_ANY != 0 {
        return Err(FileError::insecure(path, "other accounts have access"));
    }
    Ok(())
}

fn check_writers(path: &Path, metadata: &Metadata, owner: u32) -> Result<(), FileError> {
    check_owner(path, metadata, owner)?;
    if metadata.mode() & OTHERS_WRITE != 0 {
        return Err(FileError::insecure(path, "other accounts may write to it"));
    }
    Ok(())
}

fn check_owner(path: &Path, metadata: &Metadata, owner: u32) -> Result<(), FileError> {
    if metadata.uid() == owner {
        Ok(())
    } else {
        Err(FileError::insecure(path, "it belongs to another account"))
    }
}
