use std::path::Path;

use crate::account::Account;

#[cfg(unix)]
pub use tokio::net::UnixStream as LocalStream;
#[cfg(windows)]
pub use tokio::net::windows::named_pipe::NamedPipeClient as LocalStream;

#[derive(Debug, thiserror::Error)]
pub enum PeerError {
    #[error("the socket cannot be reached: {}", .0.kind())]
    Io(#[from] std::io::Error),
    #[error("the socket belongs to another user")]
    Stranger,
}

#[cfg(unix)]
pub async fn connect(path: &Path, owner: Account) -> Result<LocalStream, PeerError> {
    let stream = LocalStream::connect(path).await?;
    if stream.peer_cred()?.uid() != owner {
        return Err(PeerError::Stranger);
    }
    Ok(stream)
}

#[cfg(windows)]
pub async fn connect(path: &Path, owner: Account) -> Result<LocalStream, PeerError> {
    windows_owner::endpoint::connect(path, owner)
        .await
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::PermissionDenied => PeerError::Stranger,
            _ => PeerError::Io(error),
        })
}

#[cfg(test)]
mod tests {
    use hub_testing::{LocalListener, PrivateDirectory};

    use super::*;
    use crate::account::{ADMINISTRATOR, own_account};

    #[tokio::test]
    async fn only_the_expected_user_may_listen() {
        let folder = PrivateDirectory::new();
        let path = folder.path().join("socket");
        let missing = connect(&path, ADMINISTRATOR).await;
        assert!(matches!(missing, Err(PeerError::Io(_))));
        let _listener = LocalListener::private(&path).expect("socket");
        assert!(connect(&path, own_account().expect("own")).await.is_ok());
        assert!(matches!(
            connect(&path, ADMINISTRATOR).await,
            Err(PeerError::Stranger)
        ));
    }
}
