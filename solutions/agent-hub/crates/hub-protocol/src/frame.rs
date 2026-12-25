use buffa::{DecodeOptions, Message};

use crate::contract::MAX_FRAME_BYTES;

const LENGTH_BYTES: usize = 4;
const RECURSION_LIMIT: u32 = 8;
const UNKNOWN_FIELD_LIMIT: usize = 64;
const ELEMENT_MEMORY_LIMIT: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("an empty frame")]
    Empty,
    #[error("a frame larger than the limit")]
    TooLarge,
    #[error("the input ends inside a frame")]
    Truncated,
    #[error("bytes after the frame")]
    Trailing,
    #[error("the frame is not a valid message")]
    Malformed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub body: &'a [u8],
    pub consumed: usize,
}

pub fn encode<M: Message>(message: &M) -> Result<Vec<u8>, FrameError> {
    let body = message.encode_to_vec();
    if body.is_empty() {
        return Err(FrameError::Empty);
    }
    if body.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    let length = u32::try_from(body.len()).map_err(|_| FrameError::TooLarge)?;
    Ok([&length.to_be_bytes()[..], &body].concat())
}

pub fn split(input: &[u8]) -> Result<Option<Frame<'_>>, FrameError> {
    let Some((prefix, rest)) = input.split_first_chunk::<LENGTH_BYTES>() else {
        return Ok(None);
    };
    let length = usize::try_from(u32::from_be_bytes(*prefix)).map_err(|_| FrameError::TooLarge)?;
    if length == 0 {
        return Err(FrameError::Empty);
    }
    if length > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    Ok(rest.get(..length).map(|body| Frame {
        body,
        consumed: LENGTH_BYTES + length,
    }))
}

pub fn decode<M: Message>(input: &[u8]) -> Result<M, FrameError> {
    let frame = split(input)?.ok_or(FrameError::Truncated)?;
    if frame.consumed != input.len() {
        return Err(FrameError::Trailing);
    }
    decode_body(frame.body)
}

pub fn decode_body<M: Message>(body: &[u8]) -> Result<M, FrameError> {
    limits()
        .with_unknown_field_limit(UNKNOWN_FIELD_LIMIT)
        .decode_from_slice(body)
        .map_err(|_| FrameError::Malformed)
}

pub(crate) fn decode_canonical<M: Message>(bytes: &[u8]) -> Result<M, FrameError> {
    let message: M = limits()
        .with_unknown_field_limit(0)
        .decode_from_slice(bytes)
        .map_err(|_| FrameError::Malformed)?;
    if message.encode_to_vec() != bytes {
        return Err(FrameError::Malformed);
    }
    Ok(message)
}

fn limits() -> DecodeOptions {
    DecodeOptions::new()
        .with_max_message_size(MAX_FRAME_BYTES)
        .with_recursion_limit(RECURSION_LIMIT)
        .with_element_memory_limit(ELEMENT_MEMORY_LIMIT)
}

#[cfg(test)]
mod tests;
