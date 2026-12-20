use crate::feed::{CONTROLS, WAVE_BANDS as BANDS};

pub const INPUT: usize = BANDS * 2;
pub const LOW_HZ: f32 = 30.;
pub const HIGH_HZ: f32 = 16_000.;
const FLOOR_DB: f32 = -60.;
const CEILING_DB: f32 = 0.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Features {
    prev: [f32; BANDS],
    tone: f32,
    brightness: f32,
    flux: f32,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            prev: [0.; BANDS],
            tone: 0.,
            brightness: 0.,
            flux: 0.,
        }
    }
}

fn positive(v: f32) -> f32 {
    if v.is_finite() && v > 0. { v } else { 0. }
}

impl Features {
    pub fn push(&mut self, input: &[f32]) -> Option<[f32; CONTROLS]> {
        if input.len() < INPUT {
            return None;
        }
        let mut bands = [0f32; BANDS];
        for (i, band) in bands.iter_mut().enumerate() {
            let l = positive(input[i]);
            let r = positive(input[BANDS + i]);
            let stereo = ((l * l + r * r) * 0.5).sqrt();
            *band = stereo / (1. + stereo);
        }
        let mean = |range: std::ops::Range<usize>| {
            let n = range.len() as f32;
            bands[range].iter().sum::<f32>() / n
        };
        let low = mean(0..8);
        let body = mean(8..24);
        let air = mean(36..64);
        let rms = (bands.iter().map(|b| b * b).sum::<f32>() / BANDS as f32).sqrt();
        let total: f32 = bands.iter().sum();
        let weighted: f32 = bands.iter().enumerate().map(|(i, b)| b * i as f32).sum();
        let centroid = if total > 1e-5 {
            weighted / total / (BANDS - 1) as f32
        } else {
            self.tone
        };
        self.tone += (centroid - self.tone) * 0.22;
        let brightness = if rms > 1e-5 {
            (air / rms).clamp(0., 1.).powf(1.1)
        } else {
            0.
        };
        self.brightness += (brightness - self.brightness) * 0.3;
        let rising = bands
            .iter()
            .zip(&self.prev)
            .map(|(b, p)| (b - p).max(0.).powi(2))
            .sum::<f32>()
            / BANDS as f32;
        self.prev = bands;
        let flux = 1. - (-rising.sqrt() * 9.).exp();
        self.flux += (flux - self.flux) * 0.4;
        Some([
            1. - (-low * 4.2).exp(),
            1. - (-body * 4.2).exp(),
            1. - (-air * 5.6).exp(),
            1. - (-rms * 3.1).exp(),
            self.tone.clamp(0., 1.),
            self.brightness.clamp(0., 1.),
            self.flux.clamp(0., 1.),
            0.,
            0.,
            0.,
        ])
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[must_use]
pub fn band_edges(rate: u32, size: usize) -> [(usize, usize); BANDS] {
    let bin_hz = rate as f32 / size as f32;
    let high = HIGH_HZ.min(rate as f32 / 2.);
    let top = (high / bin_hz).floor() as usize;
    let ratio = (high / LOW_HZ).ln();
    let mut edges = [(0, 0); BANDS];
    let mut prev = ((LOW_HZ / bin_hz).floor() as usize).max(1);
    for (i, edge) in edges.iter_mut().enumerate() {
        let f = LOW_HZ * (ratio * (i + 1) as f32 / BANDS as f32).exp();
        let end = ((f / bin_hz).round() as usize).clamp(prev + 1, top.max(prev + 1));
        *edge = (prev, end);
        prev = end;
    }
    edges
}

#[must_use]
pub fn band_level(amplitude: f32) -> f32 {
    if amplitude.is_nan() || amplitude <= 0. {
        return 0.;
    }
    let db = 20. * amplitude.log10();
    ((db - FLOOR_DB) / (CEILING_DB - FLOOR_DB)).clamp(0., 1.)
}
