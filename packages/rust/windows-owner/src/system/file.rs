use std::fs::{File, OpenOptions};
use std::io::{self, Seek as _, SeekFrom};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;

use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Security::Authorization::SE_FILE_OBJECT;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ADD_FILE,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_CREATION_DISPOSITION,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_ALWAYS,
    READ_CONTROL,
};
use windows::core::HSTRING;

use super::error::failure;
use super::handle::{owned, raw};
use super::process::own_sid;
use super::security::{Descriptor, protection};
use crate::sid::Sid;

#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    #[error("{0}")]
    Insecure(&'static str),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn create_private(path: &Path) -> io::Result<File> {
    create(path, GENERIC_WRITE.0, CREATE_NEW)
}

pub fn open_private(path: &Path, owner: Sid) -> Result<File, AccessError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)?;
    check_file(&file, owner)?;
    Ok(file)
}

pub fn open_private_at_end(path: &Path) -> Result<File, AccessError> {
    let mut file = create(path, GENERIC_READ.0 | GENERIC_WRITE.0, OPEN_ALWAYS)?;
    check_file(&file, own_sid()?)?;
    file.seek(SeekFrom::End(0))?;
    Ok(file)
}

pub fn create_private_directory(path: &Path) -> io::Result<()> {
    let descriptor = only_for_the_owner("OICI")?;
    let attributes = descriptor.attributes()?;
    // SAFETY: the path ends with a zero; the attributes and their descriptor live until the call returns.
    unsafe { CreateDirectoryW(&long(path)?, Some(&raw const attributes)) }
        .map_err(|error| failure(&error))
}

pub fn check_private_directory(path: &Path, owner: Sid) -> Result<(), AccessError> {
    let directory = OpenOptions::new()
        .access_mode((FILE_READ_ATTRIBUTES | READ_CONTROL).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || is_reparse_point(metadata.file_attributes()) {
        return Err(AccessError::Insecure("not a directory"));
    }
    check_access(&directory, owner)
}

pub fn sync_directory(path: &Path) -> io::Result<()> {
    OpenOptions::new()
        .access_mode(FILE_ADD_FILE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?
        .sync_all()
}

fn create(path: &Path, access: u32, disposition: FILE_CREATION_DISPOSITION) -> io::Result<File> {
    let descriptor = only_for_the_owner("")?;
    let attributes = descriptor.attributes()?;
    // SAFETY: the path ends with a zero, the attributes and their descriptor live until the call returns, and the handle is new.
    unsafe {
        owned(CreateFileW(
            &long(path)?,
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Some(&raw const attributes),
            disposition,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        ))
    }
    .map(File::from)
}

fn long(path: &Path) -> io::Result<HSTRING> {
    Ok(HSTRING::from(std::path::absolute(path)?.as_os_str()))
}

fn only_for_the_owner(inheritance: &str) -> io::Result<Descriptor> {
    let owner = own_sid()?;
    let entries = [owner, Sid::LOCAL_SYSTEM, Sid::ADMINISTRATORS]
        .map(|account| format!("(A;{inheritance};FA;;;{account})"));
    Descriptor::parse(&format!("O:{owner}D:P{}", entries.concat()))
}

fn check_file(file: &File, owner: Sid) -> Result<(), AccessError> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || is_reparse_point(metadata.file_attributes()) {
        return Err(AccessError::Insecure("not a regular file"));
    }
    let mut details = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and the result goes to a live local.
    unsafe { GetFileInformationByHandle(raw(file), &raw mut details) }
        .map_err(|error| failure(&error))?;
    if details.nNumberOfLinks != 1 {
        return Err(AccessError::Insecure("it has a second name"));
    }
    check_access(file, owner)
}

const fn is_reparse_point(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn check_access(object: &File, owner: Sid) -> Result<(), AccessError> {
    let found = protection(object, SE_FILE_OBJECT)?;
    if found.owner != owner {
        return Err(AccessError::Insecure("it belongs to another account"));
    }
    let expected = [owner, Sid::LOCAL_SYSTEM, Sid::ADMINISTRATORS];
    let closed = found
        .accounts_with_access
        .is_some_and(|accounts| accounts.iter().all(|account| expected.contains(account)));
    if closed {
        Ok(())
    } else {
        Err(AccessError::Insecure("other accounts have access"))
    }
}
