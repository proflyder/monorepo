use std::path::PathBuf;

use super::{Link, LinkError};
use crate::account::Account;
use crate::peer::{self, LocalStream};

#[derive(Clone, Debug)]
pub struct GuardSocket {
    path: PathBuf,
    owner: Account,
}

impl GuardSocket {
    #[must_use]
    pub const fn new(path: PathBuf, owner: Account) -> Self {
        Self { path, owner }
    }

    pub async fn dial(&self) -> Result<Link<LocalStream>, LinkError> {
        Ok(Link::new(peer::connect(&self.path, self.owner).await?))
    }
}
