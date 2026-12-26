use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_owner::file;

pub use windows_owner::file::create_private_directory;

const PATIENCE: Duration = Duration::from_secs(15);
const PAUSE: Duration = Duration::from_millis(100);
const SHARING_VIOLATION: i32 = 32;

pub fn create_private(path: &Path) -> io::Result<File> {
    file::create_private(path)
}

pub fn create_unpacked(path: &Path, _executable: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

pub fn set_mode(_file: &File, _mode: u32) -> io::Result<()> {
    Ok(())
}

pub fn move_tree(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| std::fs::rename(from, to))
}

pub fn remove_if_present(path: &Path) -> io::Result<()> {
    patiently(|| super::remove(path))
}

fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let started = Instant::now();
    loop {
        match action() {
            Err(error) if is_in_use(&error) && started.elapsed() < PATIENCE => sleep(PAUSE),
            result => return result,
        }
    }
}

fn is_in_use(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied
            | io::ErrorKind::ResourceBusy
            | io::ErrorKind::DirectoryNotEmpty
    ) || error.raw_os_error() == Some(SHARING_VIOLATION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_in_use_for_a_moment_is_moved_and_removed() {
        let parent = tempfile::tempdir().expect("directory");
        let (from, to) = (parent.path().join("from"), parent.path().join("to"));
        std::fs::create_dir(&from).expect("create");
        let open = File::create_new(from.join("file")).expect("file");
        let holder = std::thread::spawn(move || {
            sleep(5 * PAUSE);
            drop(open);
        });
        move_tree(&from, &to).expect("moved");
        holder.join().expect("released");
        assert!(to.join("file").exists() && !from.exists());
        remove_if_present(&to).expect("removed");
        assert!(!to.exists());
    }
}
