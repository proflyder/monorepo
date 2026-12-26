use std::path::PathBuf;
use std::time::Duration;

use home_secret::Secret;
use serde::Deserialize;
use tokio::io::AsyncReadExt as _;
use tracing::warn;

use super::{PairingCodes, SignInError};
use crate::account::Account;
use crate::peer::{self, PeerError};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ANSWER_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug)]
pub struct PairingSocket {
    path: PathBuf,
    owner: Account,
}

#[derive(Deserialize)]
struct Issued {
    credential: String,
}

impl PairingSocket {
    #[must_use]
    pub const fn new(path: PathBuf, owner: Account) -> Self {
        Self { path, owner }
    }

    async fn answer(&self) -> Result<Vec<u8>, PeerError> {
        let stream = peer::connect(&self.path, self.owner).await?;
        let mut answer = Vec::new();
        stream
            .take(MAX_ANSWER_BYTES)
            .read_to_end(&mut answer)
            .await?;
        Ok(answer)
    }
}

impl PairingCodes for PairingSocket {
    async fn code(&self) -> Result<Secret, SignInError> {
        let answer = tokio::time::timeout(TIMEOUT, self.answer())
            .await
            .map_err(|_| SignInError::Pairing)?
            .map_err(|error| {
                warn!(%error, "no answer from the pairing socket");
                SignInError::Pairing
            })?;
        let issued: Issued = serde_json::from_slice(&answer).map_err(|_| SignInError::Pairing)?;
        if issued.credential.is_empty() {
            return Err(SignInError::Pairing);
        }
        Ok(Secret::new(issued.credential))
    }
}

#[cfg(test)]
mod tests {
    use hub_testing::{LocalListener, PrivateDirectory};
    use tokio::io::AsyncWriteExt as _;

    use super::*;
    use crate::account::{ADMINISTRATOR, own_account};

    fn socket(folder: &PrivateDirectory, answer: Vec<u8>, ends: bool) -> PairingSocket {
        let path = folder.path().join("pairing.sock");
        let listener = LocalListener::private(&path).expect("socket");
        tokio::spawn(async move {
            let mut stream = listener.accept().await.expect("accept").stream;
            let written = stream.write_all(&answer).await;
            if written.is_ok() && ends {
                stream.shutdown().await.expect("end");
                drop(stream);
            }
            std::future::pending::<()>().await;
        });
        PairingSocket::new(path, own_account().expect("account"))
    }

    #[tokio::test]
    async fn the_code_is_read_to_the_end_of_the_answer() {
        let folder = PrivateDirectory::new();
        let answer = b"{\"id\":\"x\",\n\"credential\":\"CODE\"}\n".to_vec();
        let code = socket(&folder, answer, true).code().await.expect("code");
        assert_eq!(code.expose(), "CODE");
    }

    #[tokio::test]
    async fn an_answer_without_a_whole_code_is_refused() {
        for answer in [
            Vec::new(),
            b"Token: CODE".to_vec(),
            b"{\"credential\":\"CO".to_vec(),
            b"{\"credential\":\"\"}".to_vec(),
            [vec![b' '; 16 * 1024], b"{\"credential\":\"CODE\"}".to_vec()].concat(),
        ] {
            let folder = PrivateDirectory::new();
            let refused = socket(&folder, answer, true).code().await;
            assert_eq!(refused.err(), Some(SignInError::Pairing));
        }
    }

    #[tokio::test]
    async fn a_socket_of_another_user_is_not_read() {
        let folder = PrivateDirectory::new();
        let answer = b"{\"credential\":\"CODE\"}".to_vec();
        let mut socket = socket(&folder, answer, true);
        socket.owner = ADMINISTRATOR;
        assert_eq!(socket.code().await.err(), Some(SignInError::Pairing));
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_socket_does_not_hold_the_sign_in() {
        let folder = PrivateDirectory::new();
        let answer = b"{\"credential\":\"CODE\"}".to_vec();
        let silent = socket(&folder, answer, false).code().await;
        assert_eq!(silent.err(), Some(SignInError::Pairing));
    }
}
