use std::path::PathBuf;

use tokio::net::UnixStream;

use super::{Link, LinkError};
use crate::peer;

#[derive(Clone, Debug)]
pub struct GuardSocket {
    path: PathBuf,
    owner: u32,
}

impl GuardSocket {
    #[must_use]
    pub const fn new(path: PathBuf, owner: u32) -> Self {
        Self { path, owner }
    }

    pub async fn dial(&self) -> Result<Link<UnixStream>, LinkError> {
        Ok(Link::new(peer::connect(&self.path, self.owner).await?))
    }
}
