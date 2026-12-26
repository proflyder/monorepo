use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _, symlink};
use std::path::Path;

use super::staging;

pub fn create_private(path: &Path) -> io::Result<File> {
    create(path, 0o600)
}

pub fn create_unpacked(path: &Path, executable: bool) -> io::Result<File> {
    create(path, if executable { 0o755 } else { 0o644 })
}

fn create(path: &Path, mode: u32) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

pub fn create_private_directory(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

pub fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(mode))
}

pub fn move_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::set_permissions(from, Permissions::from_mode(0o755))?;
    std::fs::rename(from, to)
}

pub fn remove_if_present(path: &Path) -> io::Result<()> {
    super::remove(path)
}

pub fn replace_link(path: &Path, target: &str) -> io::Result<()> {
    let staged = staging(path)?;
    symlink(target, &staged)?;
    std::fs::rename(&staged, path)
}

#[cfg(test)]
pub fn mode(path: &Path) -> u32 {
    path.metadata().expect("metadata").permissions().mode()
}
