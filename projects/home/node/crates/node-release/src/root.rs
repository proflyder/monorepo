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
        let mut path = self.0.clone();
        path.extend(absolute.split('/').filter(|part| !part.is_empty()));
        path
    }
}
