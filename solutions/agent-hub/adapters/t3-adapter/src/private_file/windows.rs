use std::fs::File;
use std::io;
use std::path::Path;

use windows_owner::file::{self, AccessError};

use super::denied;
use crate::account::{Account, own_account};

pub use windows_owner::file::{create_private, sync_directory as sync_folder};

pub fn private_folder(path: &Path) -> io::Result<()> {
    match file::create_private_directory(path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    file::check_private_directory(path, own_account()?).map_err(refused)
}

pub fn open_private(path: &Path) -> io::Result<File> {
    file::open_private(path, own_account()?).map_err(refused)
}

pub fn open_owned_by(path: &Path, folder: &Path, owner: Account) -> io::Result<File> {
    file::check_private_directory(folder, owner).map_err(refused)?;
    file::open_private(path, owner).map_err(refused)
}

pub fn open_private_of(path: &Path, folder: &Path, owner: Account) -> io::Result<File> {
    open_owned_by(path, folder, owner)
}

fn refused(error: AccessError) -> io::Error {
    match error {
        AccessError::Insecure(reason) => denied(reason),
        AccessError::Io(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use windows_owner::Sid;

    use super::super::{read_owned_by, read_private, replace_private};
    use super::*;

    #[test]
    fn private_files_need_the_right_owner_and_a_closed_folder() {
        let parent = tempfile::tempdir().expect("folder");
        let folder = parent.path().join("state");
        private_folder(&folder).expect("created");
        private_folder(&folder).expect("reused");
        let path = folder.join("token");
        replace_private(&path, b"first").expect("write");
        replace_private(&path, b"second").expect("replace");
        assert_eq!(read_private(&path, 6).expect("read"), b"second");
        assert!(read_private(&path, 5).is_err());
        assert_eq!(fs::read_dir(&folder).expect("list").count(), 1);
        let own = own_account().expect("own");
        assert!(read_owned_by(&path, own, 100).is_ok());
        assert!(read_owned_by(&path, Sid::LOCAL_SYSTEM, 100).is_err());
        let open = parent.path().join("token");
        fs::write(&open, b"value").expect("write");
        fs::hard_link(&path, folder.join("second")).expect("link");
        assert!(read_private(&path, 100).is_err());
        assert!(private_folder(&path).is_err());
    }
}
