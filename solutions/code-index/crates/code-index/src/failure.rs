use std::io;
use std::path::Path;

pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

pub const USAGE: u8 = 2;
pub const NOT_INDEXED: u8 = 3;
pub const FAILED: u8 = 4;

impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: USAGE,
            message: message.into(),
        }
    }

    pub fn not_indexed(what: &str) -> Self {
        Self {
            code: NOT_INDEXED,
            message: format!("{what} is not indexed; use rg; registration is the owner's decision"),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            code: FAILED,
            message: message.into(),
        }
    }

    pub fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        move |error| Self::failed(format!("{}: {error}", path.display()))
    }
}

impl From<code_index_core::Error> for Failure {
    fn from(error: code_index_core::Error) -> Self {
        let message = error.to_string();
        match error {
            code_index_core::Error::Glob(_) => Self::usage(message),
            code_index_core::Error::Git { .. } => Self::failed(format!(
                "{message}; check that git is installed and can read this repository"
            )),
            _ => Self::failed(message),
        }
    }
}
