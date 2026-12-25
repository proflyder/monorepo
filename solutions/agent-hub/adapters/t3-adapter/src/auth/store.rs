use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::TokenStore;
use crate::private_file::{read_private, replace_private};

const MAX_FILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenRecord {
    pub token: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub to_revoke: Vec<String>,
}

impl std::fmt::Debug for TokenRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TokenRecord")
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct FileTokenStore(PathBuf);

impl FileTokenStore {
    #[must_use]
    pub const fn new(path: PathBuf) -> Self {
        Self(path)
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> io::Result<Option<TokenRecord>> {
        match read_private(&self.0, MAX_FILE_BYTES) {
            Ok(content) => serde_json::from_slice(&content).map(Some).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "the token file is damaged")
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn save(&self, record: &TokenRecord) -> io::Result<()> {
        replace_private(&self.0, &serde_json::to_vec(record)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_returns_and_a_damaged_file_is_an_error_without_content() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("token.json");
        let store = FileTokenStore::new(path.clone());
        assert_eq!(store.load().expect("empty"), None);
        let record = TokenRecord {
            token: "canary".to_owned(),
            issued_at_ms: 1,
            expires_at_ms: 2,
            to_revoke: vec!["older".to_owned()],
        };
        store.save(&record).expect("save");
        assert_eq!(store.load().expect("load"), Some(record.clone()));
        assert!(!format!("{record:?}").contains("canary"));
        replace_private(&path, b"{\"token\":\"canary\"}").expect("damage");
        let error = store.load().expect_err("damaged");
        assert!(!format!("{error}{error:?}").contains("canary"));
    }
}
