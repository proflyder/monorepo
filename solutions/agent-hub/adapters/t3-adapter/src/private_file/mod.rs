#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::Path;

pub use system::private_folder;

use crate::account::Account;

pub fn read_private(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    read_limited(system::open_private(path)?, limit)
}

pub fn read_owned_by(path: &Path, owner: Account, limit: u64) -> io::Result<Vec<u8>> {
    read_limited(system::open_owned_by(path, folder_of(path)?, owner)?, limit)
}

pub fn read_private_of(path: &Path, owner: Account, limit: u64) -> io::Result<Vec<u8>> {
    let file = system::open_private_of(path, folder_of(path)?, owner)?;
    read_limited(file, limit)
}

pub fn replace_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let folder = folder_of(path)?;
    let temporary = folder.join(format!(".{}.tmp", hex::encode(crate::random::bytes::<8>())));
    let written = write_new(&temporary, content).and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    system::sync_folder(folder)
}

fn folder_of(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| denied("the file has no parent directory"))
}

fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = system::create_private(path)?;
    file.write_all(content)?;
    file.sync_all()
}

fn read_limited(file: File, limit: u64) -> io::Result<Vec<u8>> {
    let mut content = Vec::new();
    file.take(limit + 1).read_to_end(&mut content)?;
    if content.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file is larger than its limit",
        ));
    }
    Ok(content)
}

fn denied(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, reason)
}
