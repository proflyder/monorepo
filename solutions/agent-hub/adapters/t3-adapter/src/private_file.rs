use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;

use rustix::fs::OFlags;

const FOR_OTHERS: u32 = 0o077;
const WRITABLE_BY_OTHERS: u32 = 0o022;

pub fn read_private(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let (file, mode, _) = open_regular(path)?;
    if mode & FOR_OTHERS != 0 {
        return Err(denied("a private file is open to other accounts"));
    }
    read_limited(file, limit)
}

pub fn read_owned_by(path: &Path, owner: u32, limit: u64) -> io::Result<Vec<u8>> {
    let folder = path
        .parent()
        .ok_or_else(|| denied("the file has no parent directory"))?;
    let folder = fs::metadata(folder)?;
    let (file, mode, uid) = open_regular(path)?;
    let trusted = |uid: u32, mode: u32| uid == owner && mode & WRITABLE_BY_OTHERS == 0;
    if !trusted(uid, mode) || !trusted(folder.uid(), folder.mode()) {
        return Err(denied(
            "the file or its directory can be changed by an account other than its owner",
        ));
    }
    read_limited(file, limit)
}

pub fn replace_private(path: &Path, content: &[u8]) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| denied("the file has no parent directory"))?;
    let temporary = folder.join(format!(".{}.tmp", hex::encode(crate::random::bytes::<8>())));
    let written = write_new(&temporary, content).and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    File::open(folder)?.sync_all()
}

fn write_new(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content)?;
    file.sync_all()
}

fn open_regular(path: &Path) -> io::Result<(File, u32, u32)> {
    let flags =
        i32::try_from((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits()).map_err(io::Error::other)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(denied("not a regular file"));
    }
    Ok((file, metadata.mode(), metadata.uid()))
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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
    }

    fn folder() -> tempfile::TempDir {
        let folder = tempfile::tempdir().expect("folder");
        set_mode(folder.path(), 0o755);
        folder
    }

    #[test]
    fn a_private_file_survives_a_round_trip_and_has_a_limit() {
        let folder = folder();
        let path = folder.path().join("token");
        replace_private(&path, b"first").expect("write");
        replace_private(&path, b"second").expect("replace");
        assert_eq!(read_private(&path, 6).expect("read"), b"second");
        assert!(read_private(&path, 5).is_err());
        assert_eq!(fs::read_dir(folder.path()).expect("list").count(), 1);
    }

    #[test]
    fn a_private_file_open_to_others_or_behind_a_link_is_refused() {
        let folder = folder();
        let path = folder.path().join("token");
        replace_private(&path, b"value").expect("write");
        let link = folder.path().join("link");
        symlink(&path, &link).expect("link");
        assert!(read_private(&link, 100).is_err());
        assert!(read_private(folder.path(), 100).is_err());
        set_mode(&path, 0o640);
        assert!(read_private(&path, 100).is_err());
    }

    #[test]
    fn an_owned_file_needs_its_owner_and_a_closed_directory() {
        let folder = folder();
        let path = folder.path().join("targets");
        fs::write(&path, b"{}").expect("write");
        set_mode(&path, 0o644);
        let owner = fs::metadata(&path).expect("metadata").uid();
        assert!(read_owned_by(&path, owner, 100).is_ok());
        assert!(read_owned_by(&path, owner + 1, 100).is_err());
        set_mode(&path, 0o664);
        assert!(read_owned_by(&path, owner, 100).is_err());
        set_mode(&path, 0o644);
        set_mode(folder.path(), 0o777);
        assert!(read_owned_by(&path, owner, 100).is_err());
    }
}
