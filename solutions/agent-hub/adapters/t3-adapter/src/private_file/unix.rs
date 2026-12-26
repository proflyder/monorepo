use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;

use rustix::fs::OFlags;

use super::denied;
use crate::account::{Account, own_account};

const FOR_OTHERS: u32 = 0o077;
const WRITABLE_BY_OTHERS: u32 = 0o022;

pub fn private_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    let folder = path.symlink_metadata()?;
    if folder.is_dir() && folder.uid() == own_account()? && folder.mode() & FOR_OTHERS == 0 {
        Ok(())
    } else {
        Err(denied("it must be a folder only this user can open"))
    }
}

pub fn open_private(path: &Path) -> io::Result<File> {
    let (file, mode, _) = open_regular(path)?;
    if mode & FOR_OTHERS != 0 {
        return Err(denied("a private file is open to other accounts"));
    }
    Ok(file)
}

pub fn open_owned_by(path: &Path, folder: &Path, owner: Account) -> io::Result<File> {
    open_trusted(path, folder, owner, WRITABLE_BY_OTHERS)
}

pub fn open_private_of(path: &Path, folder: &Path, owner: Account) -> io::Result<File> {
    open_trusted(path, folder, owner, FOR_OTHERS)
}

fn open_trusted(path: &Path, folder: &Path, owner: Account, forbidden: u32) -> io::Result<File> {
    let folder = fs::metadata(folder)?;
    let (file, mode, uid) = open_regular(path)?;
    let trusted = |uid: u32, mode: u32| uid == owner && mode & forbidden == 0;
    if !trusted(uid, mode) || !trusted(folder.uid(), folder.mode()) {
        return Err(denied(
            "the file or its directory is open to an account other than its owner",
        ));
    }
    Ok(file)
}

pub fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub fn sync_folder(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::super::{read_owned_by, read_private, replace_private};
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

    #[test]
    fn a_folder_others_can_open_is_refused() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("state/signals");
        private_folder(&path).expect("created");
        private_folder(&path).expect("reused");
        set_mode(&path, 0o750);
        assert!(private_folder(&path).is_err());
    }
}
