use std::path::{Path, PathBuf};

use super::rules::GitDirs;
use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingCopy {
    pub root: PathBuf,
    pub common_dir: PathBuf,
    pub is_main: bool,
}

impl WorkingCopy {
    pub fn containing(path: &Path) -> Result<Self> {
        let start = path.canonicalize().map_err(Error::io(path))?;
        let root = start
            .ancestors()
            .find(|dir| dir.join(".git").symlink_metadata().is_ok())
            .ok_or_else(|| Error::NotGit(start.clone()))?;
        let dirs = GitDirs::find(root)?;
        let canonical = |dir: &Path| dir.canonicalize().map_err(Error::io(dir));
        let common_dir = canonical(&dirs.common)?;
        Ok(Self {
            root: root.to_path_buf(),
            is_main: canonical(&dirs.own)? == common_dir,
            common_dir,
        })
    }
}

pub fn linked_copies(common_dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(common_dir.join("worktrees")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut roots = Vec::new();
    for entry in entries {
        let dir = entry?.path();
        let link = match std::fs::read_to_string(dir.join("gitdir")) {
            Ok(link) => link,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if let Some(root) = dir.join(link.trim_end_matches(['\n', '\r'])).parent() {
            roots.push(canonical_prefix(root));
        }
    }
    roots.sort_unstable();
    roots.dedup();
    Ok(roots)
}

fn canonical_prefix(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|known| {
            let real = known.canonicalize().ok()?;
            let rest = path.strip_prefix(known).ok()?;
            Some(if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            })
        })
        .unwrap_or_else(|| path.to_path_buf())
}
