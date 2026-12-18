#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    S16,
    S24,
    S32,
}

impl SampleFormat {
    #[must_use]
    pub fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            16 => Some(Self::S16),
            24 => Some(Self::S24),
            32 => Some(Self::S32),
            _ => None,
        }
    }

    #[must_use]
    pub fn bytes(self) -> usize {
        match self {
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S32 => 4,
        }
    }

    fn sample(self, b: &[u8]) -> f32 {
        match self {
            Self::S16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
            Self::S24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            Self::S32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
        }
    }
}

pub fn for_each_frame(
    data: &[u8],
    format: SampleFormat,
    channels: usize,
    mut sink: impl FnMut(f32, f32),
) {
    if channels == 0 {
        return;
    }
    let width = format.bytes();
    let stride = width * channels;
    let right = width * (channels.min(2) - 1);
    for frame in data.chunks_exact(stride) {
        sink(
            format.sample(&frame[..width]),
            format.sample(&frame[right..right + width]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(data: &[u8], format: SampleFormat, channels: usize) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        for_each_frame(data, format, channels, |l, r| out.push((l, r)));
        out
    }

    #[test]
    fn decodes_s16_stereo() {
        let data = [0x00, 0x40, 0x00, 0xc0, 0xff, 0x7f, 0x00, 0x80];
        assert_eq!(
            collect(&data, SampleFormat::S16, 2),
            vec![(0.5, -0.5), (32_767.0 / 32_768.0, -1.0)]
        );
    }

    #[test]
    fn decodes_s24_packed() {
        let data = [0x00, 0x00, 0x40, 0x00, 0x00, 0xc0];
        assert_eq!(collect(&data, SampleFormat::S24, 2), vec![(0.5, -0.5)]);
    }

    #[test]
    fn decodes_s32() {
        let data = [0, 0, 0, 0x40, 0, 0, 0, 0xc0];
        assert_eq!(collect(&data, SampleFormat::S32, 2), vec![(0.5, -0.5)]);
    }

    #[test]
    fn mono_feeds_both_sides_and_partial_frames_are_ignored() {
        let data = [0x00, 0x40, 0x00];
        assert_eq!(collect(&data, SampleFormat::S16, 1), vec![(0.5, 0.5)]);
        assert!(collect(&data, SampleFormat::S16, 0).is_empty());
    }

    #[test]
    fn bit_depths() {
        assert_eq!(SampleFormat::from_bits(24), Some(SampleFormat::S24));
        assert_eq!(SampleFormat::from_bits(8), None);
    }
}
