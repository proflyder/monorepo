use std::io;
use std::time::Duration;

use buffa::Message;
use hub_protocol::frame::{self, FrameError};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::time::timeout;

const READ_BYTES: usize = 4096;
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
pub const FAREWELL: Duration = Duration::from_secs(1);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("the peer left")]
    Closed,
    #[error("the peer was too slow")]
    TimedOut,
    #[error("the peer broke the framing: {0}")]
    Frame(#[from] FrameError),
}

impl From<io::Error> for WireError {
    fn from(_: io::Error) -> Self {
        Self::Closed
    }
}

pub struct FrameChannel<S> {
    stream: S,
    buffer: Vec<u8>,
}

impl<S> FrameChannel<S> {
    pub const fn new(stream: S) -> Self {
        Self {
            stream,
            buffer: Vec::new(),
        }
    }

    pub fn into_parts(self) -> (S, Vec<u8>) {
        (self.stream, self.buffer)
    }
}

impl<S: AsyncRead + Unpin> FrameChannel<S> {
    pub async fn next<M: Message>(&mut self, idle: Duration) -> Result<M, WireError> {
        if self.buffer.is_empty() {
            timeout(idle, self.fill())
                .await
                .map_err(|_| WireError::TimedOut)??;
        }
        let body = timeout(FRAME_TIMEOUT, self.body())
            .await
            .map_err(|_| WireError::TimedOut)??;
        Ok(frame::decode_body(&body)?)
    }

    pub async fn interrupted(&mut self) {
        if self.buffer.is_empty() {
            let _ = self.fill().await;
        }
    }

    async fn body(&mut self) -> Result<Vec<u8>, WireError> {
        loop {
            if let Some(frame) = frame::split(&self.buffer)? {
                let (body, consumed) = (frame.body.to_vec(), frame.consumed);
                self.buffer.drain(..consumed);
                return Ok(body);
            }
            self.fill().await?;
        }
    }

    async fn fill(&mut self) -> Result<(), WireError> {
        let mut chunk = [0; READ_BYTES];
        let read = self.stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(WireError::Closed);
        }
        self.buffer.extend_from_slice(&chunk[..read]);
        Ok(())
    }
}

impl<S: AsyncWrite + Unpin> FrameChannel<S> {
    pub async fn finish(&mut self) {
        let _ = timeout(FAREWELL, self.stream.shutdown()).await;
    }

    pub async fn send<M: Message>(&mut self, message: &M) -> Result<(), WireError> {
        send(&mut self.stream, message).await
    }
}

pub async fn send<S, M>(stream: &mut S, message: &M) -> Result<(), WireError>
where
    S: AsyncWrite + Unpin,
    M: Message,
{
    let bytes = frame::encode(message)?;
    timeout(WRITE_TIMEOUT, async {
        stream.write_all(&bytes).await?;
        stream.flush().await
    })
    .await
    .map_err(|_| WireError::TimedOut)??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use hub_protocol::channel::{ClientFrame, OpenApp};
    use tokio::io::duplex;

    use super::*;

    const IDLE: Duration = Duration::from_secs(30);

    fn message() -> ClientFrame {
        ClientFrame {
            request_id: 5,
            request: OpenApp {
                app_id: "terminal".to_owned(),
                ..OpenApp::default()
            }
            .into(),
            ..ClientFrame::default()
        }
    }

    #[tokio::test]
    async fn bytes_after_a_frame_are_kept() {
        let (mut peer, stream) = duplex(1024);
        let mut bytes = frame::encode(&message()).expect("frame");
        bytes.extend_from_slice(b"GET / HTTP/1.1");
        for byte in bytes {
            peer.write_all(&[byte]).await.expect("write");
        }
        let mut channel = FrameChannel::new(stream);
        let received: ClientFrame = channel.next(IDLE).await.expect("frame");
        assert_eq!(received, message());
        drop(peer);
        let (mut stream, mut rest) = channel.into_parts();
        stream.read_to_end(&mut rest).await.expect("rest");
        assert_eq!(rest, b"GET / HTTP/1.1");
    }

    #[tokio::test]
    async fn a_wrong_length_is_refused_before_the_body_arrives() {
        for prefix in [[0, 0, 0, 0], [0xff, 0xff, 0xff, 0xff], [0, 0, 0x40, 1]] {
            let (mut peer, stream) = duplex(1024);
            peer.write_all(&prefix).await.expect("write");
            let received = FrameChannel::new(stream).next::<ClientFrame>(IDLE).await;
            assert!(matches!(received, Err(WireError::Frame(_))), "{prefix:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn silence_and_half_a_frame_time_out() {
        let (mut peer, stream) = duplex(1024);
        let mut channel = FrameChannel::new(stream);
        let started = tokio::time::Instant::now();
        assert_eq!(
            channel.next::<ClientFrame>(IDLE).await,
            Err(WireError::TimedOut)
        );
        assert_eq!(started.elapsed(), IDLE);
        peer.write_all(&[0, 0]).await.expect("write");
        assert_eq!(
            channel.next::<ClientFrame>(IDLE).await,
            Err(WireError::TimedOut)
        );
        assert_eq!(started.elapsed(), IDLE + FRAME_TIMEOUT);
        drop(peer);
        assert_eq!(
            channel.next::<ClientFrame>(IDLE).await,
            Err(WireError::Closed)
        );
    }
}
