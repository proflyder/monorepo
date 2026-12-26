use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Root(PathBuf);

impl Root {
    #[must_use]
    pub fn system() -> Self {
        Self(PathBuf::from("/"))
    }

    #[must_use]
    pub fn at(directory: &Path) -> Self {
        Self(directory.to_owned())
    }

    #[must_use]
    pub fn base(&self) -> &Path {
        &self.0
    }

    #[must_use]
    pub fn path(&self, absolute: &str) -> PathBuf {
        self.0.join(absolute.trim_start_matches('/'))
    }
}
