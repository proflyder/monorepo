use crate::extract::{CONTROLS, Frame};

pub const MAGIC: [u8; 2] = *b"BM";
pub const VERSION: u8 = 1;
pub const HEADER: usize = 11;
pub const MAX_FRAMES: usize = 25;
pub const CONTENT_TYPE: &str = "application/x-bulb-motion";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Frames = 0,
    Stop = 1,
    Idle = 2,
}

impl Kind {
    fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(Self::Frames),
            1 => Some(Self::Stop),
            2 => Some(Self::Idle),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: Kind,
    pub epoch: u16,
    pub seq: u32,
    pub frames: Vec<Frame>,
}

impl Packet {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let count = self.frames.len().min(MAX_FRAMES);
        let mut out = Vec::with_capacity(HEADER + count * CONTROLS);
        out.extend_from_slice(&MAGIC);
        out.push(VERSION);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.push(count as u8);
        for frame in &self.frames[..count] {
            out.extend_from_slice(frame);
        }
        out
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<(Self, usize)> {
        let head = bytes.get(..HEADER)?;
        if head[..2] != MAGIC || head[2] != VERSION {
            return None;
        }
        let kind = Kind::from_byte(head[3])?;
        let count = usize::from(head[10]);
        if count > MAX_FRAMES {
            return None;
        }
        let size = HEADER + count * CONTROLS;
        let body = bytes.get(HEADER..size)?;
        let frames = body.as_chunks::<CONTROLS>().0.to_vec();
        let packet = Self {
            kind,
            epoch: u16::from_le_bytes([head[4], head[5]]),
            seq: u32::from_le_bytes([head[6], head[7], head[8], head[9]]),
            frames,
        };
        Some((packet, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Packet {
            kind: Kind::Frames,
            epoch: 7,
            seq: 0x0102_0304,
            frames: vec![[1; CONTROLS], [2; CONTROLS]],
        };
        let bytes = p.encode();
        assert_eq!(bytes.len(), HEADER + 2 * CONTROLS);
        assert_eq!(&bytes[..4], b"BM\x01\x00");
        assert_eq!(Packet::decode(&bytes), Some((p, bytes.len())));
    }

    #[test]
    fn rejects_garbage_and_waits_for_more_bytes() {
        let p = Packet {
            kind: Kind::Idle,
            epoch: 1,
            seq: 0,
            frames: vec![],
        };
        let bytes = p.encode();
        assert_eq!(Packet::decode(&bytes[..HEADER - 1]), None);
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(Packet::decode(&bad), None);
        let mut kind = bytes;
        kind[3] = 9;
        assert_eq!(Packet::decode(&kind), None);
    }
}
