use std::io;
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("not the root of a git working copy: {}", .0.display())]
    NotGit(PathBuf),
    #[error("git {command} failed: {message}")]
    Git {
        command: &'static str,
        message: String,
    },
    #[error("invalid include or exclude rule: {0}")]
    Glob(String),
    #[error("segment is damaged: {0}")]
    Corrupt(&'static str),
    #[error(
        "segment has format {format} and word rules {text}, expected {expected_format} and {expected_text}"
    )]
    Version {
        format: u32,
        text: u32,
        expected_format: u32,
        expected_text: u32,
    },
    #[error("working copy is too large: {0}")]
    TooLarge(&'static str),
}

impl Error {
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        let path = path.to_path_buf();
        move |source| Self::Io { path, source }
    }
}
