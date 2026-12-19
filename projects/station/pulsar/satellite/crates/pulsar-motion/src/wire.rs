use bulb::audio::SPECTRUM_BANDS;

use crate::extract::{Bands, CONTROLS, Frame, Hop};

pub const MAGIC: [u8; 2] = *b"BM";
pub const VERSION: u8 = 1;
pub const SPECTRUM_VERSION: u8 = 2;
pub const HEADER: usize = 11;
pub const SPECTRUM_HEADER: usize = HEADER + 1;
pub const MAX_FRAMES: usize = 25;
pub const BATCH: usize = 5;
pub const CONTENT_TYPE: &str = "application/x-bulb-motion";
pub const SPECTRUM_HOP: usize = CONTROLS + SPECTRUM_BANDS;
pub const MAX_PACKET: usize = SPECTRUM_HEADER + BATCH * SPECTRUM_HOP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Controls,
    Spectrum,
}

impl Layout {
    #[must_use]
    pub fn from_query(query: &str) -> Self {
        let wants = query.split('&').any(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            key == "bands" && value.parse::<usize>().is_ok_and(|n| n > 0)
        });
        if wants {
            Self::Spectrum
        } else {
            Self::Controls
        }
    }
}

#[derive(Clone, Copy)]
pub struct Datagram {
    kind: Kind,
    epoch: u16,
    seq: u32,
    count: usize,
    hops: [Hop; BATCH],
}

impl Datagram {
    #[must_use]
    pub fn encode(kind: Kind, epoch: u16, seq: u32, hops: &[Hop]) -> Self {
        let count = hops.len().min(BATCH);
        let mut slots = [Hop::default(); BATCH];
        slots[..count].copy_from_slice(&hops[..count]);
        Self {
            kind,
            epoch,
            seq,
            count,
            hops: slots,
        }
    }

    pub fn write(&self, layout: Layout, out: &mut Vec<u8>) {
        out.clear();
        out.extend_from_slice(&MAGIC);
        out.push(match layout {
            Layout::Controls => VERSION,
            Layout::Spectrum => SPECTRUM_VERSION,
        });
        out.push(self.kind as u8);
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.push(self.count as u8);
        if layout == Layout::Spectrum {
            out.push(SPECTRUM_BANDS as u8);
        }
        for hop in &self.hops[..self.count] {
            out.extend_from_slice(&hop.controls);
            if layout == Layout::Spectrum {
                out.extend_from_slice(&hop.bands);
            }
        }
    }

    #[must_use]
    pub fn bytes(&self, layout: Layout) -> Vec<u8> {
        let mut out = Vec::with_capacity(MAX_PACKET);
        self.write(layout, &mut out);
        out
    }
}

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
    pub bands: Vec<Bands>,
}

impl Packet {
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<(Self, usize)> {
        let head = bytes.get(..HEADER)?;
        if head[..2] != MAGIC {
            return None;
        }
        let kind = Kind::from_byte(head[3])?;
        let count = usize::from(head[10]);
        if count > MAX_FRAMES {
            return None;
        }
        let (header, width) = match head[2] {
            VERSION => (HEADER, 0),
            SPECTRUM_VERSION => (SPECTRUM_HEADER, usize::from(*bytes.get(HEADER)?)),
            _ => return None,
        };
        let stride = CONTROLS + width;
        let size = header + count * stride;
        let body = bytes.get(header..size)?;
        let mut frames = Vec::with_capacity(count);
        let mut bands = Vec::new();
        for hop in body.chunks_exact(stride) {
            let (controls, spectrum) = hop.split_at(CONTROLS);
            frames.push(controls.try_into().ok()?);
            if width == SPECTRUM_BANDS {
                bands.push(spectrum.try_into().ok()?);
            }
        }
        let packet = Self {
            kind,
            epoch: u16::from_le_bytes([head[4], head[5]]),
            seq: u32::from_le_bytes([head[6], head[7], head[8], head[9]]),
            frames,
            bands,
        };
        Some((packet, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hop(c: u8, b: u8) -> Hop {
        Hop {
            controls: [c; CONTROLS],
            bands: [b; SPECTRUM_BANDS],
        }
    }

    #[test]
    fn controls_layout_is_the_version_one_packet() {
        let d = Datagram::encode(Kind::Frames, 7, 0x0102_0304, &[hop(1, 9), hop(2, 9)]);
        let bytes = d.bytes(Layout::Controls);
        assert_eq!(bytes.len(), HEADER + 2 * CONTROLS);
        assert_eq!(&bytes[..4], b"BM\x01\x00");
        let (p, used) = Packet::decode(&bytes).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(p.frames, vec![[1; CONTROLS], [2; CONTROLS]]);
        assert!(p.bands.is_empty());
        assert_eq!((p.epoch, p.seq), (7, 0x0102_0304));
    }

    #[test]
    fn spectrum_layout_carries_bands_after_each_frame() {
        let d = Datagram::encode(Kind::Frames, 3, 10, &[hop(1, 40), hop(2, 80)]);
        let bytes = d.bytes(Layout::Spectrum);
        assert_eq!(bytes.len(), SPECTRUM_HEADER + 2 * SPECTRUM_HOP);
        assert_eq!(&bytes[..4], b"BM\x02\x00");
        assert_eq!(bytes[HEADER], SPECTRUM_BANDS as u8);
        assert_eq!(bytes[SPECTRUM_HEADER + CONTROLS], 40);
        let (p, used) = Packet::decode(&bytes).unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(p.frames, vec![[1; CONTROLS], [2; CONTROLS]]);
        assert_eq!(p.bands, vec![[40; SPECTRUM_BANDS], [80; SPECTRUM_BANDS]]);
        assert_eq!(Packet::decode(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn control_packets_have_no_frames_in_either_layout() {
        let d = Datagram::encode(Kind::Stop, 1, 5, &[]);
        assert_eq!(d.bytes(Layout::Controls).len(), HEADER);
        assert_eq!(d.bytes(Layout::Spectrum).len(), SPECTRUM_HEADER);
    }

    #[test]
    fn batches_are_capped() {
        let hops = [hop(0, 0); BATCH + 3];
        let d = Datagram::encode(Kind::Frames, 0, 0, &hops);
        assert_eq!(d.bytes(Layout::Spectrum).len(), MAX_PACKET);
    }

    #[test]
    fn bands_are_asked_for_in_the_query() {
        assert_eq!(Layout::from_query(""), Layout::Controls);
        assert_eq!(Layout::from_query("x=1"), Layout::Controls);
        assert_eq!(Layout::from_query("bands=0"), Layout::Controls);
        assert_eq!(Layout::from_query("bands=x"), Layout::Controls);
        assert_eq!(Layout::from_query("bands=64"), Layout::Spectrum);
        assert_eq!(Layout::from_query("a=b&bands=32"), Layout::Spectrum);
    }

    #[test]
    fn rejects_garbage_and_waits_for_more_bytes() {
        let bytes = Datagram::encode(Kind::Idle, 1, 0, &[]).bytes(Layout::Controls);
        assert_eq!(Packet::decode(&bytes[..HEADER - 1]), None);
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(Packet::decode(&bad), None);
        let mut kind = bytes.clone();
        kind[3] = 9;
        assert_eq!(Packet::decode(&kind), None);
        let mut version = bytes;
        version[2] = 3;
        assert_eq!(Packet::decode(&version), None);
    }
}
