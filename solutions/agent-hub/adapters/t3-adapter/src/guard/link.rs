use std::time::Duration;

use hub_protocol::adapter::{__buffa::oneof::adapter_to_guard, AdapterToGuard, GuardToAdapter};
use hub_protocol::contract::ADAPTER_VERSIONS;
use hub_protocol::frame::{self, FrameError};
use hub_protocol::version::VersionError;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use crate::peer::PeerError;

const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("the guard socket failed: {}", .0.kind())]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error("the first frame of the guard: {reason}")]
    Version {
        request_id: u64,
        reason: VersionError,
    },
    #[error(transparent)]
    Peer(#[from] PeerError),
    #[error("the guard closed the connection")]
    Closed,
    #[error("the guard did not answer in time")]
    Timeout,
    #[error("the guard sent a message that does not fit here")]
    OutOfPlace,
}

#[derive(Debug)]
pub struct Link<S> {
    stream: S,
    received: Vec<u8>,
    greeted: bool,
    checked: bool,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Link<S> {
    pub const fn new(stream: S) -> Self {
        Self {
            stream,
            received: Vec::new(),
            greeted: false,
            checked: false,
        }
    }

    pub async fn receive(&mut self) -> Result<GuardToAdapter, LinkError> {
        loop {
            if let Some(message) = self.take()? {
                return self.check(message);
            }
            if self.stream.read_buf(&mut self.received).await? == 0 {
                return Err(LinkError::Closed);
            }
        }
    }

    pub async fn send(
        &mut self,
        request_id: u64,
        body: adapter_to_guard::Body,
    ) -> Result<(), LinkError> {
        let mut message = AdapterToGuard {
            request_id,
            body: Some(body),
            ..AdapterToGuard::default()
        };
        if !self.greeted {
            message.versions = buffa::MessageField::some(ADAPTER_VERSIONS.into());
        }
        let bytes = frame::encode(&message)?;
        tokio::time::timeout(WRITE_TIMEOUT, self.stream.write_all(&bytes))
            .await
            .map_err(|_| LinkError::Timeout)??;
        self.greeted = true;
        Ok(())
    }

    fn take(&mut self) -> Result<Option<GuardToAdapter>, LinkError> {
        let Some(frame) = frame::split(&self.received)? else {
            return Ok(None);
        };
        let message = frame::decode_body(frame.body)?;
        let consumed = frame.consumed;
        self.received.drain(..consumed);
        Ok(Some(message))
    }

    fn check(&mut self, message: GuardToAdapter) -> Result<GuardToAdapter, LinkError> {
        if !self.checked {
            ADAPTER_VERSIONS
                .negotiate(message.versions.as_option())
                .map_err(|reason| LinkError::Version {
                    request_id: message.request_id,
                    reason,
                })?;
            self.checked = true;
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::adapter::AdapterSignal;
    use hub_protocol::common::VersionRange;
    use tokio::io::duplex;

    use super::*;

    fn message(request_id: u64, versions: Option<(u32, u32)>) -> Vec<u8> {
        let mut message = GuardToAdapter {
            request_id,
            ..GuardToAdapter::default()
        };
        if let Some((min, max)) = versions {
            message.versions = buffa::MessageField::some(VersionRange {
                min,
                max,
                ..VersionRange::default()
            });
        }
        frame::encode(&message).expect("frame")
    }

    #[tokio::test]
    async fn frames_split_anywhere_arrive_whole() {
        let (guard, adapter) = duplex(1);
        let mut link = Link::new(adapter);
        let bytes = [message(7, Some((2, 2))), message(8, None)].concat();
        tokio::spawn(async move {
            let mut guard = guard;
            guard.write_all(&bytes).await.expect("write");
        });
        assert_eq!(link.receive().await.expect("first").request_id, 7);
        assert_eq!(link.receive().await.expect("second").request_id, 8);
        assert!(matches!(link.receive().await, Err(LinkError::Closed)));
    }

    #[tokio::test]
    async fn the_first_frame_must_carry_a_common_version() {
        for versions in [None, Some((3, 4)), Some((1, 1)), Some((0, 2))] {
            let (mut guard, adapter) = duplex(1024);
            guard.write_all(&message(5, versions)).await.expect("write");
            assert!(matches!(
                Link::new(adapter).receive().await,
                Err(LinkError::Version { request_id: 5, .. })
            ));
        }
    }

    #[tokio::test]
    async fn an_oversized_frame_ends_the_link() {
        let (mut guard, adapter) = duplex(1024);
        guard.write_all(&[0, 1, 0, 0]).await.expect("write");
        assert!(matches!(
            Link::new(adapter).receive().await,
            Err(LinkError::Frame(FrameError::TooLarge))
        ));
    }

    #[tokio::test]
    async fn only_the_first_sent_frame_names_the_versions() {
        let (mut guard, adapter) = duplex(1024);
        let mut link = Link::new(adapter);
        for number in 1..=2 {
            link.send(number, AdapterSignal::default().into())
                .await
                .expect("send");
        }
        drop(link);
        let mut bytes = Vec::new();
        guard.read_to_end(&mut bytes).await.expect("read");
        let first = frame::split(&bytes).expect("frame").expect("whole");
        let one: AdapterToGuard = frame::decode_body(first.body).expect("message");
        let two: AdapterToGuard = frame::decode(&bytes[first.consumed..]).expect("message");
        assert!(one.versions.as_option().is_some());
        assert!(two.versions.as_option().is_none());
    }
}
