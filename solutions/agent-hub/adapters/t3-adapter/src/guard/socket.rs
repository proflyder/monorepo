use std::path::PathBuf;

use tokio::net::UnixStream;

use super::{Link, LinkError};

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
        let stream = UnixStream::connect(&self.path).await?;
        if stream.peer_cred()?.uid() != self.owner {
            return Err(LinkError::Stranger);
        }
        Ok(Link::new(stream))
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::UnixListener;

    use super::*;

    #[tokio::test]
    async fn only_the_expected_user_may_be_the_guard() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("guard.sock");
        let _listener = UnixListener::bind(&path).expect("socket");
        let user = rustix::process::geteuid().as_raw();
        assert!(GuardSocket::new(path.clone(), user).dial().await.is_ok());
        assert!(matches!(
            GuardSocket::new(path, user + 1).dial().await,
            Err(LinkError::Stranger)
        ));
    }
}
