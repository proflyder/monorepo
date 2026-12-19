use bulb::audio::{Analyzer, SPECTRUM_BANDS};

use crate::pcm::{SampleFormat, for_each_frame};

pub const CONTROLS: usize = 10;
const FIRST_EVENT: usize = 7;

pub type Frame = [u8; CONTROLS];
pub type Bands = [u8; SPECTRUM_BANDS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hop {
    pub controls: Frame,
    pub bands: Bands,
}

impl Default for Hop {
    fn default() -> Self {
        Self {
            controls: [0; CONTROLS],
            bands: [0; SPECTRUM_BANDS],
        }
    }
}

#[must_use]
pub fn quantize_bands(values: &[f32; SPECTRUM_BANDS]) -> Bands {
    values.map(|v| {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        (v * 255.0).round() as u8
    })
}

#[must_use]
pub fn quantize(values: [f32; CONTROLS]) -> Frame {
    std::array::from_fn(|i| {
        let v = if values[i].is_finite() {
            values[i].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = (v * 255.0).round() as u8;
        if i >= FIRST_EVENT && v > 0.0 {
            q.max(1)
        } else {
            q
        }
    })
}

struct Input {
    analyzer: Analyzer,
    format: SampleFormat,
    channels: usize,
}

#[derive(Default)]
pub struct Extractor {
    input: Option<Input>,
    epoch: u16,
}

impl Extractor {
    #[must_use]
    pub fn supports(rate: u32) -> bool {
        (32_000..=96_000).contains(&rate) && rate.is_multiple_of(100)
    }

    pub fn configure(&mut self, rate: u32, channels: u8, bits: u8) -> bool {
        self.epoch = self.epoch.wrapping_add(1);
        self.input = SampleFormat::from_bits(bits)
            .filter(|_| channels > 0 && Self::supports(rate))
            .map(|format| Input {
                analyzer: Analyzer::new(rate),
                format,
                channels: usize::from(channels),
            });
        self.input.is_some()
    }

    pub fn stop(&mut self) {
        if self.input.take().is_some() {
            self.epoch = self.epoch.wrapping_add(1);
        }
    }

    #[must_use]
    pub fn epoch(&self) -> u16 {
        self.epoch
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.input.is_some()
    }

    pub fn push(&mut self, data: &[u8], mut hop: impl FnMut(Hop)) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        let analyzer = &mut input.analyzer;
        let mut spectrum = [0.0; SPECTRUM_BANDS];
        for_each_frame(data, input.format, input.channels, |left, right| {
            if let Some(values) = analyzer.push(left, right) {
                analyzer.spectrum(&mut spectrum);
                hop(Hop {
                    controls: quantize(values),
                    bands: quantize_bands(&spectrum),
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_quantization() {
        let mut v = [0.0; CONTROLS];
        v[7] = 0.0001;
        v[0] = 0.0001;
        v[3] = f32::NAN;
        v[4] = 2.0;
        let q = quantize(v);
        assert_eq!(q[7], 1);
        assert_eq!(q[0], 0);
        assert_eq!(q[3], 0);
        assert_eq!(q[4], 255);
        assert_eq!(f32::from(q[4]) / 255.0, 1.0);
    }

    #[test]
    fn bands_quantize_to_full_scale() {
        let mut v = [0.5; SPECTRUM_BANDS];
        v[0] = f32::NAN;
        v[1] = 3.0;
        v[2] = -1.0;
        let q = quantize_bands(&v);
        assert_eq!(&q[..4], &[0, 255, 0, 128]);
    }

    #[test]
    fn a_tone_lights_one_band() {
        let mut e = Extractor::default();
        assert!(e.configure(48_000, 2, 16));
        let pcm: Vec<u8> = (0..48_000)
            .flat_map(|n| {
                let v = (16_000.0 * (std::f32::consts::TAU * 1000.0 * n as f32 / 48_000.0).sin())
                    as i16;
                let b = v.to_le_bytes();
                [b[0], b[1], b[0], b[1]]
            })
            .collect();
        let mut last = Hop::default();
        e.push(&pcm, |h| last = h);
        let loudest = last
            .bands
            .iter()
            .enumerate()
            .max_by_key(|(_, b)| **b)
            .map(|(i, _)| i)
            .unwrap();
        let edges = bulb::audio::band_edges(48_000, 2048);
        let (lo, hi) = edges[loudest];
        assert!((lo..hi).contains(&43), "band {loudest} {lo}..{hi}");
        assert!(last.bands[loudest] > 200);
        assert!(last.bands[0] < 60);
    }

    #[test]
    fn rejects_unsupported_streams_and_bumps_epoch() {
        let mut e = Extractor::default();
        assert!(!e.configure(22_050, 2, 16));
        assert!(!e.configure(48_000, 2, 8));
        assert!(!e.configure(48_000, 0, 16));
        assert!(e.configure(44_100, 2, 16));
        let before = e.epoch();
        e.stop();
        assert_eq!(e.epoch(), before.wrapping_add(1));
        e.stop();
        assert_eq!(e.epoch(), before.wrapping_add(1));
    }

    #[test]
    fn one_frame_per_ten_milliseconds() {
        let mut e = Extractor::default();
        assert!(e.configure(48_000, 2, 16));
        let pcm = vec![0u8; 48_000 * 4];
        let mut hops = 0;
        e.push(&pcm, |_| hops += 1);
        assert_eq!(hops, 100);
    }
}
