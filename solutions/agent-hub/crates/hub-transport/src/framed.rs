use std::io;

use buffa::Message;
use bytes::{Buf as _, Bytes, BytesMut};
use hub_protocol::contract::MAX_FRAME_BYTES;
use hub_protocol::frame::{self, FrameError};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::ByteStream;

const LENGTH_BYTES: usize = 4;

#[derive(Debug, thiserror::Error)]
pub enum FramedError {
    #[error("the stream ended")]
    Closed,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Frame(#[from] FrameError),
}

#[derive(Debug)]
pub struct Framed<S> {
    stream: S,
    buffer: BytesMut,
}

impl<S: ByteStream> Framed<S> {
    #[must_use]
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            buffer: BytesMut::new(),
        }
    }

    pub async fn read<M: Message>(&mut self) -> Result<M, FramedError> {
        loop {
            if let Some(frame) = frame::split(&self.buffer)? {
                let message = frame::decode_body(frame.body);
                let consumed = frame.consumed;
                self.buffer.advance(consumed);
                return Ok(message?);
            }
            self.buffer
                .reserve((LENGTH_BYTES + MAX_FRAME_BYTES).saturating_sub(self.buffer.len()));
            if self.stream.read_buf(&mut self.buffer).await? == 0 {
                return Err(match self.buffer.is_empty() {
                    true => FramedError::Closed,
                    false => FrameError::Truncated.into(),
                });
            }
        }
    }

    pub async fn write<M: Message>(&mut self, message: &M) -> Result<(), FramedError> {
        let bytes = frame::encode(message)?;
        self.stream.write_all(&bytes).await?;
        self.stream.flush().await?;
        Ok(())
    }

    #[must_use]
    pub fn into_parts(self) -> (S, Bytes) {
        (self.stream, self.buffer.freeze())
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::tunnel::Drain;
    use tokio::io::duplex;

    use super::*;

    fn drain(grace_s: u32) -> Drain {
        Drain {
            grace_s,
            ..Drain::default()
        }
    }

    #[tokio::test]
    async fn frames_split_at_any_byte_and_leftovers_survive() {
        let (mut sender, receiver) = duplex(64);
        let first = frame::encode(&drain(7)).expect("frame");
        let writer = tokio::spawn(async move {
            for byte in &first {
                sender.write_all(&[*byte]).await.expect("write");
                tokio::task::yield_now().await;
            }
            let tail = [&frame::encode(&drain(8)).expect("frame")[..], b"raw"].concat();
            sender.write_all(&tail).await.expect("write");
            sender
        });
        let mut framed = Framed::new(receiver);
        assert_eq!(framed.read::<Drain>().await.expect("first").grace_s, 7);
        let _sender = writer.await.expect("writer");
        assert_eq!(framed.read::<Drain>().await.expect("second").grace_s, 8);
        assert_eq!(&framed.into_parts().1[..], b"raw");
    }

    #[tokio::test]
    async fn an_oversized_length_and_a_cut_frame_are_errors() {
        let (mut sender, receiver) = duplex(64);
        sender.write_all(&[0, 1, 0, 0]).await.expect("write");
        let error = Framed::new(receiver).read::<Drain>().await.err();
        assert!(matches!(
            error,
            Some(FramedError::Frame(FrameError::TooLarge))
        ));

        let (mut sender, receiver) = duplex(64);
        sender.write_all(&[0, 0, 0, 2, 8]).await.expect("write");
        drop(sender);
        let error = Framed::new(receiver).read::<Drain>().await.err();
        assert!(matches!(
            error,
            Some(FramedError::Frame(FrameError::Truncated))
        ));
    }
}
