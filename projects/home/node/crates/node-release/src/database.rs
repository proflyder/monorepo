use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use crate::system::remove_if_present;
use crate::version::Version;

#[derive(Clone, Debug)]
pub struct Databases {
    live: PathBuf,
    copy: PathBuf,
}

impl Databases {
    #[must_use]
    pub fn new(live: &Path, backups: &Path, version: Version) -> Self {
        Self {
            live: live.to_owned(),
            copy: backups.join(version.to_string()),
        }
    }

    pub fn back_up(&self) -> anyhow::Result<()> {
        remove_if_present(&self.copy)?;
        std::fs::create_dir_all(&self.copy)?;
        for name in databases(&self.live)? {
            copy(&self.live.join(&name), &self.copy.join(&name))?;
        }
        Ok(())
    }

    pub fn keep_only(backups: &Path, version: Version) -> anyhow::Result<()> {
        let kept = version.to_string();
        for entry in std::fs::read_dir(backups)? {
            let entry = entry?;
            if entry.file_name() != OsStr::new(&kept) {
                remove_if_present(&entry.path())?;
            }
        }
        Ok(())
    }

    pub fn restore(&self) -> anyhow::Result<()> {
        let saved = databases(&self.copy)?;
        ensure!(self.copy.is_dir(), "there is no copy to restore");
        for name in databases(&self.live)? {
            std::fs::remove_file(self.live.join(name))?;
        }
        for name in saved {
            copy(&self.copy.join(&name), &self.live.join(&name))?;
        }
        Ok(())
    }
}

fn copy(from: &Path, to: &Path) -> anyhow::Result<()> {
    std::fs::copy(from, to).with_context(|| format!("cannot copy {}", from.display()))?;
    Ok(std::fs::File::options().write(true).open(to)?.sync_all()?)
}

fn databases(directory: &Path) -> anyhow::Result<Vec<String>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("cannot list the databases"),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if is_database(&name) {
            if !entry.file_type()?.is_file() {
                bail!("a database is not a plain file");
            }
            names.extend(name.into_string());
        }
    }
    Ok(names)
}

fn is_database(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        [".sqlite", ".sqlite-wal", ".sqlite-shm"]
            .iter()
            .any(|ending| name.ends_with(ending))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(directory: &Path, version: &str) -> Databases {
        Databases::new(
            &directory.join("userdata"),
            &directory.join("backups"),
            version.parse().expect("version"),
        )
    }

    fn setup() -> (tempfile::TempDir, Databases) {
        let directory = tempfile::tempdir().expect("directory");
        let databases = at(directory.path(), "0.1.0");
        std::fs::create_dir_all(&databases.live).expect("create");
        (directory, databases)
    }

    fn put(databases: &Databases, name: &str, text: &str) {
        std::fs::write(databases.live.join(name), text).expect("write");
    }

    #[test]
    fn a_restore_brings_back_exactly_the_copied_files() {
        let (_directory, databases) = setup();
        put(&databases, "statev2.sqlite", "old");
        put(&databases, "statev2.sqlite-wal", "old log");
        put(&databases, "settings.json", "settings");
        databases.back_up().expect("back up");
        assert!(!databases.copy.join("settings.json").exists());
        put(&databases, "statev2.sqlite", "new");
        std::fs::remove_file(databases.live.join("statev2.sqlite-wal")).expect("remove");
        put(&databases, "statev2.sqlite-shm", "new index");
        put(&databases, "statev3.sqlite", "new schema");
        databases.restore().expect("restore");
        let mut names = super::databases(&databases.live).expect("list");
        names.sort();
        assert_eq!(names, ["statev2.sqlite", "statev2.sqlite-wal"]);
        let text = std::fs::read_to_string(databases.live.join("statev2.sqlite"));
        assert_eq!(text.expect("read"), "old");
    }

    #[test]
    fn only_the_newest_copy_is_kept() {
        let (directory, databases) = setup();
        databases.back_up().expect("back up");
        at(directory.path(), "0.2.0").back_up().expect("back up");
        let next = "0.2.0".parse().expect("version");
        Databases::keep_only(&directory.path().join("backups"), next).expect("prune");
        assert!(!databases.copy.exists());
        assert!(directory.path().join("backups/0.2.0").exists());
    }

    #[test]
    fn a_missing_copy_keeps_the_live_files() {
        let (_directory, databases) = setup();
        put(&databases, "statev2.sqlite", "live");
        assert!(databases.restore().is_err());
        assert!(databases.live.join("statev2.sqlite").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        let (directory, databases) = setup();
        let secret = directory.path().join("secret");
        std::fs::write(&secret, "secret").expect("write");
        std::os::unix::fs::symlink(&secret, databases.live.join("statev2.sqlite")).expect("link");
        assert!(databases.back_up().is_err());
    }
}
