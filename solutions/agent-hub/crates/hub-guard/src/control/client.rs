use std::io;
use std::path::Path;

use hub_transport::ByteStream;
use tokio::io::BufStream;

use super::protocol::{Command, Reply, read, write};
use crate::platform;

#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("cannot talk to the guard: {0}")]
    Io(#[from] io::Error),
    #[error("the guard ended the conversation")]
    Closed,
    #[error("{0}")]
    Refused(String),
}

pub struct ControlClient(BufStream<Box<dyn ByteStream>>);

impl ControlClient {
    pub async fn connect(socket: &Path) -> Result<Self, ControlError> {
        Ok(Self(BufStream::new(platform::connect(socket).await?)))
    }

    pub async fn send(&mut self, command: &Command) -> Result<(), ControlError> {
        Ok(write(&mut self.0, command).await?)
    }

    pub async fn receive(&mut self) -> Result<Reply, ControlError> {
        match read(&mut self.0).await? {
            Some(Reply::Error(message)) => Err(ControlError::Refused(message)),
            Some(reply) => Ok(reply),
            None => Err(ControlError::Closed),
        }
    }

    pub async fn call(&mut self, command: &Command) -> Result<Reply, ControlError> {
        self.send(command).await?;
        self.receive().await
    }
}
