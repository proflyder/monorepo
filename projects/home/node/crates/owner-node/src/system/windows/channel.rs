use std::io;
use std::path::Path;

use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};
use windows_owner::process::own_sid;
use windows_owner::{Sid, endpoint};

#[derive(Debug)]
pub struct Listener {
    endpoint: endpoint::Listener,
    owner: Sid,
}

impl Listener {
    pub fn bind(path: &Path) -> io::Result<Self> {
        Ok(Self {
            endpoint: endpoint::Listener::bind(path)?,
            owner: own_sid()?,
        })
    }

    pub async fn accept(&self) -> io::Result<NamedPipeServer> {
        loop {
            match self.endpoint.accept().await {
                Ok((stream, user)) if user == self.owner => return Ok(stream),
                Ok(_) => {}
                Err(error) => eprintln!("a caller was refused: {error}"),
            }
        }
    }
}

pub async fn connect(path: &Path) -> io::Result<NamedPipeClient> {
    endpoint::connect(path, own_sid()?).await
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[tokio::test]
    async fn an_answer_arrives_whole() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("pairing.sock");
        let listener = Listener::bind(&path).expect("listener");
        let calling = tokio::spawn(async move {
            let mut answer = Vec::new();
            let mut stream = connect(&path).await.expect("connect");
            stream.read_to_end(&mut answer).await.expect("read");
            answer
        });
        let mut stream = listener.accept().await.expect("accept");
        stream.write_all(b"code").await.expect("write");
        drop(stream);
        assert_eq!(calling.await.expect("client"), b"code");
    }
}
