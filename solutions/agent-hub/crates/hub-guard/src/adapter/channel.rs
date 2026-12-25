use std::time::Duration;

use hub_protocol::adapter::{AdapterToGuard, GuardToAdapter};
use hub_protocol::contract::ADAPTER_VERSIONS;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

use crate::session::wire::{self, FrameChannel, WireError};

const SILENCE: Duration = Duration::from_secs(365 * 24 * 3600);

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error("no common version")]
    Version,
    #[error("the message belongs on the other socket")]
    Mode,
}

pub struct AdapterReader<R> {
    channel: FrameChannel<R>,
    negotiated: bool,
}

impl<R: AsyncRead + Unpin> AdapterReader<R> {
    pub const fn new(reader: R) -> Self {
        Self {
            channel: FrameChannel::new(reader),
            negotiated: false,
        }
    }

    pub async fn next(&mut self) -> Result<AdapterToGuard, AdapterError> {
        let frame: AdapterToGuard = self.channel.next(SILENCE).await?;
        if !self.negotiated {
            ADAPTER_VERSIONS
                .negotiate(frame.versions.as_option())
                .map_err(|_| AdapterError::Version)?;
            self.negotiated = true;
        }
        Ok(frame)
    }
}

pub async fn send_all<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut frames: mpsc::Receiver<GuardToAdapter>,
) {
    while let Some(frame) = frames.recv().await {
        if wire::send(&mut writer, &frame).await.is_err() {
            break;
        }
    }
}
