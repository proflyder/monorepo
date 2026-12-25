use std::path::Path;

use tokio::net::UnixStream;

#[derive(Debug, thiserror::Error)]
pub enum PeerError {
    #[error("the socket cannot be reached: {}", .0.kind())]
    Io(#[from] std::io::Error),
    #[error("the socket belongs to another user")]
    Stranger,
}

pub async fn connect(path: &Path, owner: u32) -> Result<UnixStream, PeerError> {
    let stream = UnixStream::connect(path).await?;
    if stream.peer_cred()?.uid() != owner {
        return Err(PeerError::Stranger);
    }
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use tokio::net::UnixListener;

    use super::*;

    #[tokio::test]
    async fn only_the_expected_user_may_listen() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("socket");
        assert!(matches!(connect(&path, 0).await, Err(PeerError::Io(_))));
        let _listener = UnixListener::bind(&path).expect("socket");
        let user = rustix::process::geteuid().as_raw();
        assert!(connect(&path, user).await.is_ok());
        assert!(matches!(
            connect(&path, user + 1).await,
            Err(PeerError::Stranger)
        ));
    }
}
