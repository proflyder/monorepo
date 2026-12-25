use hub_protocol::key::NodeId;
use rustls::server::Acceptor;
use tokio::io::{AsyncRead, AsyncReadExt as _};

pub const MAX_HELLO_BYTES: usize = 16 * 1024;
pub const UNRECOGNIZED_NAME_ALERT: [u8; 7] = [21, 3, 3, 0, 2, 2, 112];

const READ_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HelloError {
    #[error("the connection ended before a complete ClientHello")]
    Closed,
    #[error("the ClientHello is larger than the limit")]
    TooLarge,
    #[error("the first bytes are not a TLS ClientHello")]
    Malformed,
    #[error("the server name is missing or not a node")]
    Name,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Hello {
    pub node: NodeId,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct HelloReader {
    acceptor: Acceptor,
    bytes: Vec<u8>,
}

impl HelloReader {
    pub fn push(&mut self, mut input: &[u8]) -> Result<Option<NodeId>, HelloError> {
        if self.bytes.len() + input.len() > MAX_HELLO_BYTES {
            return Err(HelloError::TooLarge);
        }
        self.bytes.extend_from_slice(input);
        while !input.is_empty() {
            self.acceptor
                .read_tls(&mut input)
                .map_err(|_| HelloError::Malformed)?;
            let accepted = self.acceptor.accept().map_err(|_| HelloError::Malformed)?;
            if let Some(accepted) = accepted {
                return accepted
                    .client_hello()
                    .server_name()
                    .and_then(|name| NodeId::from_server_name(name).ok())
                    .map(Some)
                    .ok_or(HelloError::Name);
            }
        }
        Ok(None)
    }

    const fn remaining(&self) -> usize {
        MAX_HELLO_BYTES - self.bytes.len()
    }
}

pub async fn read(stream: &mut (impl AsyncRead + Unpin)) -> Result<Hello, HelloError> {
    let mut reader = HelloReader::default();
    let mut chunk = [0; READ_BYTES];
    loop {
        let limit = reader.remaining().min(READ_BYTES);
        if limit == 0 {
            return Err(HelloError::TooLarge);
        }
        let count = stream
            .read(&mut chunk[..limit])
            .await
            .map_err(|_| HelloError::Closed)?;
        if count == 0 {
            return Err(HelloError::Closed);
        }
        if let Some(node) = reader.push(&chunk[..count])? {
            return Ok(Hello {
                node,
                bytes: reader.bytes,
            });
        }
    }
}

#[cfg(test)]
mod tests;
