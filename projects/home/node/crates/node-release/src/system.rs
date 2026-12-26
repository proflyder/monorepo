use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("cannot start {program}: {source}")]
    Start {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} failed with {status}: {message}")]
    Failed {
        program: String,
        status: String,
        message: String,
    },
}

pub trait System {
    fn run(&self, program: &str, arguments: &[&str]) -> Result<String, CommandError>;

    fn own(&self, path: &Path, user: u32, group: u32) -> std::io::Result<()>;
}

pub fn complete(command: &mut Command) -> Result<String, CommandError> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().map_err(|source| CommandError::Start {
        program: program.clone(),
        source,
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(CommandError::Failed {
        program,
        status: output.status.to_string(),
        message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

fn staging(path: &Path) -> std::io::Result<std::path::PathBuf> {
    let name = path
        .file_name()
        .ok_or(std::io::ErrorKind::InvalidInput)?
        .to_string_lossy();
    let staged = path.with_file_name(format!(".{name}.new"));
    match std::fs::remove_file(&staged) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(staged),
    }
}

pub fn replace_file(
    path: &Path,
    contents: &[u8],
    mode: u32,
    prepare: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let staged = staging(path)?;
    let replaced = write_staged(&staged, contents, mode, prepare)
        .and_then(|()| std::fs::rename(&staged, path));
    if replaced.is_err() {
        remove_if_present(&staged)?;
    }
    replaced
}

fn write_staged(
    staged: &Path,
    contents: &[u8],
    mode: u32,
    prepare: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(staged)?;
    file.write_all(contents)?;
    prepare(staged)?;
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    file.sync_all()
}

pub fn replace_link(path: &Path, target: &str) -> std::io::Result<()> {
    let staged = staging(path)?;
    symlink(target, &staged)?;
    std::fs::rename(&staged, path)
}

pub fn remove_if_present(path: &Path) -> std::io::Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_as_a_whole_with_its_mode() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("file");
        std::fs::write(&path, "old").expect("write");
        replace_file(&path, b"new", 0o640, |_| Ok(())).expect("replace");
        assert_eq!(std::fs::read(&path).expect("read"), b"new");
        let mode = path.metadata().expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        replace_file(&path, b"lost", 0o640, |_| {
            Err(std::io::ErrorKind::PermissionDenied.into())
        })
        .expect_err("the owner cannot be set");
        assert_eq!(
            std::fs::read_dir(directory.path()).expect("list").count(),
            1
        );
        assert_eq!(std::fs::read(&path).expect("read"), b"new");
    }

    #[test]
    fn a_link_is_removed_without_its_target() {
        let directory = tempfile::tempdir().expect("directory");
        let target = directory.path().join("target");
        std::fs::create_dir(&target).expect("create");
        let link = directory.path().join("link");
        replace_link(&link, target.to_str().expect("text")).expect("link");
        replace_link(&link, target.to_str().expect("text")).expect("again");
        remove_if_present(&link).expect("remove");
        remove_if_present(&link).expect("already gone");
        assert!(target.is_dir());
        assert!(!link.exists());
    }
}
