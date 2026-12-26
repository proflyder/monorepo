use std::path::{Path, PathBuf};

use hub_identity::file::create_private_directory;
use tempfile::TempDir;

pub struct PrivateDirectory {
    path: PathBuf,
    _parent: TempDir,
}

impl PrivateDirectory {
    #[must_use]
    pub fn new() -> Self {
        let short = if cfg!(unix) {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let parent = tempfile::Builder::new()
            .prefix("hub")
            .tempdir_in(short)
            .expect("directory");
        let path = parent.path().join("private");
        create_private_directory(&path).expect("private directory");
        Self {
            path,
            _parent: parent,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Default for PrivateDirectory {
    fn default() -> Self {
        Self::new()
    }
}
