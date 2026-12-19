use crate::feed::{BANDS, WAVE_BANDS};

pub const FFT_SIZE: usize = 2048;
pub const FRAME_HZ: f64 = 30.;
pub const LOW_HZ: f32 = bulb::audio::SPECTRUM_LOW_HZ;
pub const HIGH_HZ: f32 = bulb::audio::SPECTRUM_HIGH_HZ;

pub type Frame = Box<[f32; BANDS]>;
pub type Captured = (Frame, f32);
pub const SILENCE_DB: f32 = -120.;

#[must_use]
pub fn power_db(power: f64) -> f32 {
    if power > 0. && power.is_finite() {
        ((10. * power.log10()) as f32).max(SILENCE_DB)
    } else {
        SILENCE_DB
    }
}

pub fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2. * std::f32::consts::PI / len as f32;
        let (ws, wc) = angle.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1f32, 0f32);
            for k in 0..len / 2 {
                let a = start + k;
                let b = a + len / 2;
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next = cr * wc - ci * ws;
                ci = cr * ws + ci * wc;
                cr = next;
            }
        }
        len <<= 1;
    }
}

#[must_use]
pub fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2. * std::f32::consts::PI * i as f32 / n as f32).cos())
        .collect()
}

#[must_use]
pub fn band_edges(rate: u32, size: usize) -> [(usize, usize); WAVE_BANDS] {
    bulb::audio::band_edges(rate, size)
}

#[must_use]
pub fn level(amplitude: f32) -> f32 {
    bulb::audio::band_level(amplitude)
}

pub struct Analyzer {
    hop: usize,
    since: usize,
    power: f64,
    levels: Vec<f32>,
    rings: [Vec<f32>; 2],
    head: usize,
    window: Vec<f32>,
    norm: f32,
    edges: [(usize, usize); WAVE_BANDS],
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Analyzer {
    #[must_use]
    pub fn new(rate: u32) -> Self {
        let window = hann(FFT_SIZE);
        let norm = 2. / window.iter().sum::<f32>();
        Self {
            hop: ((f64::from(rate) / FRAME_HZ).round() as usize).max(1),
            since: 0,
            power: 0.,
            levels: Vec::new(),
            rings: [vec![0.; FFT_SIZE], vec![0.; FFT_SIZE]],
            head: 0,
            window,
            norm,
            edges: band_edges(rate, FFT_SIZE),
            re: vec![0.; FFT_SIZE],
            im: vec![0.; FFT_SIZE],
        }
    }

    #[must_use]
    pub const fn hop(&self) -> usize {
        self.hop
    }

    fn sample(&mut self, l: f32, r: f32, out: &mut Vec<Frame>) {
        let clean = |v: f32| if v.is_finite() { v } else { 0. };
        let (l, r) = (clean(l), clean(r));
        self.rings[0][self.head] = l;
        self.rings[1][self.head] = r;
        self.head = (self.head + 1) % FFT_SIZE;
        self.power += f64::from(l.mul_add(l, r * r)) * 0.5;
        self.since += 1;
        if self.since >= self.hop {
            self.levels.push(power_db(self.power / self.hop as f64));
            self.since = 0;
            self.power = 0.;
            out.push(self.frame());
        }
    }

    pub fn captured(&mut self, frames: &mut Vec<Frame>, out: &mut Vec<Captured>) {
        let levels = self.levels.drain(..);
        out.extend(frames.drain(..).zip(levels));
    }

    pub fn push_interleaved(&mut self, samples: &[f32], channels: usize, out: &mut Vec<Frame>) {
        if channels == 0 {
            return;
        }
        for chunk in samples.chunks_exact(channels) {
            let l = chunk[0];
            let r = if channels > 1 { chunk[1] } else { l };
            self.sample(l, r, out);
        }
    }

    pub fn push_planar(&mut self, left: &[f32], right: &[f32], out: &mut Vec<Frame>) {
        for (&l, &r) in left.iter().zip(right) {
            self.sample(l, r, out);
        }
    }

    pub fn push_silence(&mut self, frames: usize, out: &mut Vec<Frame>) {
        for _ in 0..frames {
            self.sample(0., 0., out);
        }
    }

    fn frame(&mut self) -> Frame {
        let mut bands = Box::new([0f32; BANDS]);
        for channel in 0..2 {
            for i in 0..FFT_SIZE {
                let at = (self.head + i) % FFT_SIZE;
                self.re[i] = self.rings[channel][at] * self.window[i];
                self.im[i] = 0.;
            }
            fft(&mut self.re, &mut self.im);
            for (band, &(lo, hi)) in self.edges.iter().enumerate() {
                let peak = (lo..hi.min(FFT_SIZE / 2))
                    .map(|k| self.re[k].hypot(self.im[k]))
                    .fold(0f32, f32::max);
                bands[channel * WAVE_BANDS + band] = level(peak * self.norm);
            }
        }
        bands
    }
}

#[must_use]
pub fn peak(frame: &[f32; BANDS]) -> f32 {
    frame.iter().copied().fold(0., f32::max)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    I16,
    I24,
    I32,
}

impl SampleFormat {
    #[must_use]
    pub const fn from_wave(float: bool, bits: u16) -> Option<Self> {
        match (float, bits) {
            (true, 32) => Some(Self::F32),
            (false, 16) => Some(Self::I16),
            (false, 24) => Some(Self::I24),
            (false, 32) => Some(Self::I32),
            _ => None,
        }
    }

    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::I16 => 2,
            Self::I24 => 3,
            Self::F32 | Self::I32 => 4,
        }
    }
}

pub fn decode(bytes: &[u8], format: SampleFormat, out: &mut Vec<f32>) {
    out.clear();
    let chunks = bytes.chunks_exact(format.bytes());
    match format {
        SampleFormat::F32 => {
            out.extend(chunks.map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        }
        SampleFormat::I16 => {
            out.extend(chunks.map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32_768.));
        }
        SampleFormat::I24 => out.extend(
            chunks.map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.),
        ),
        SampleFormat::I32 => out.extend(
            chunks.map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .flat_map(|i| {
                let v = amp * (2. * std::f32::consts::PI * hz * i as f32 / rate as f32).sin();
                [v, v]
            })
            .collect()
    }

    fn band_of(edges: &[(usize, usize)], rate: u32, hz: f32) -> usize {
        let bin = (hz * FFT_SIZE as f32 / rate as f32).round() as usize;
        edges
            .iter()
            .position(|&(lo, hi)| bin >= lo && bin < hi)
            .unwrap()
    }

    #[test]
    fn fft_finds_a_pure_bin() {
        let n = 64;
        let mut re: Vec<f32> = (0..n)
            .map(|i| (2. * std::f32::consts::PI * 5. * i as f32 / n as f32).cos())
            .collect();
        let mut im = vec![0.; n];
        fft(&mut re, &mut im);
        let mags: Vec<f32> = re.iter().zip(&im).map(|(r, i)| r.hypot(*i)).collect();
        assert!((mags[5] - 32.).abs() < 1e-3);
        assert!((mags[59] - 32.).abs() < 1e-3);
        assert!(
            mags.iter()
                .enumerate()
                .all(|(k, m)| k == 5 || k == 59 || *m < 1e-3)
        );
    }

    #[test]
    fn edges_are_monotonic_and_cover_the_range() {
        for rate in [44_100, 48_000, 96_000] {
            let e = band_edges(rate, FFT_SIZE);
            assert!(e.windows(2).all(|w| w[0].1 == w[1].0 && w[0].0 < w[0].1));
            let bin_hz = rate as f32 / FFT_SIZE as f32;
            assert!((e[0].0 as f32 * bin_hz - LOW_HZ).abs() < bin_hz);
            assert!(e[63].1 as f32 * bin_hz >= HIGH_HZ - bin_hz);
        }
    }

    #[test]
    fn level_maps_decibels_to_unit_range() {
        assert_eq!(level(0.), 0.);
        assert_eq!(level(f32::NAN), 0.);
        assert!((level(1.) - 1.).abs() < 1e-6);
        assert!((level(10f32.powf(-30. / 20.)) - 0.5).abs() < 1e-4);
        assert_eq!(level(1e-6), 0.);
        assert_eq!(level(4.), 1.);
    }

    #[test]
    fn each_frame_carries_the_rms_of_its_hop_in_dbfs() {
        let rate = 48_000;
        let mut a = Analyzer::new(rate);
        let mut frames = Vec::new();
        let mut out = Vec::new();
        a.push_interleaved(&sine(rate, 440., 0.5, rate as usize), 2, &mut frames);
        a.push_silence(rate as usize / 2, &mut frames);
        a.captured(&mut frames, &mut out);
        assert_eq!(out.len(), 45);
        let expect = 20. * (0.5f32 / 2f32.sqrt()).log10();
        assert!(
            (out[10].1 - expect).abs() < 0.3,
            "{} vs {expect}",
            out[10].1
        );
        assert_eq!(out[44].1, SILENCE_DB);
        assert!(frames.is_empty());
    }

    #[test]
    fn frames_arrive_at_thirty_hertz() {
        let mut a = Analyzer::new(48_000);
        let mut out = Vec::new();
        a.push_silence(48_000, &mut out);
        assert_eq!(out.len(), 30);
        assert!(out.iter().all(|f| peak(f) == 0.));
    }

    #[test]
    fn a_tone_lights_its_band_in_both_channels() {
        let rate = 48_000;
        let mut a = Analyzer::new(rate);
        let mut out = Vec::new();
        a.push_interleaved(&sine(rate, 1000., 0.5, FFT_SIZE * 2), 2, &mut out);
        let last = out.last().unwrap();
        let band = band_of(&band_edges(rate, FFT_SIZE), rate, 1000.);
        let expect = level(0.5);
        assert!(
            (last[band] - expect).abs() < 0.03,
            "{} vs {expect}",
            last[band]
        );
        assert!((last[WAVE_BANDS + band] - last[band]).abs() < 1e-5);
        let far = band_of(&band_edges(rate, FFT_SIZE), rate, 60.);
        assert!(last[far] < 0.2);
    }

    #[test]
    fn planar_and_interleaved_agree() {
        let rate = 44_100;
        let data = sine(rate, 440., 0.25, 4096);
        let (l, r): (Vec<f32>, Vec<f32>) = data.chunks(2).map(|c| (c[0], c[1])).unzip();
        let (mut a, mut b) = (Analyzer::new(rate), Analyzer::new(rate));
        let (mut x, mut y) = (Vec::new(), Vec::new());
        a.push_interleaved(&data, 2, &mut x);
        b.push_planar(&l, &r, &mut y);
        assert_eq!(x, y);
    }

    #[test]
    fn mono_is_duplicated_and_garbage_is_dropped() {
        let mut a = Analyzer::new(48_000);
        let mut out = Vec::new();
        let mut data = vec![f32::NAN; 3000];
        data.extend(sine(48_000, 2000., 0.5, 3000).into_iter().step_by(2));
        a.push_interleaved(&data, 1, &mut out);
        let last = out.last().unwrap();
        assert!(last.iter().all(|v| v.is_finite()));
        assert_eq!(last[..WAVE_BANDS], last[WAVE_BANDS..]);
        a.push_interleaved(&data, 0, &mut out);
    }

    #[test]
    fn decodes_wave_formats() {
        let mut out = Vec::new();
        decode(&0.5f32.to_le_bytes(), SampleFormat::F32, &mut out);
        assert_eq!(out, vec![0.5]);
        decode(&[0x00, 0x80, 0xFF, 0x7F], SampleFormat::I16, &mut out);
        assert_eq!(out[0], -1.);
        assert!((out[1] - 1.).abs() < 1e-4);
        decode(&[0, 0, 0x40, 0, 0, 0xC0], SampleFormat::I24, &mut out);
        assert_eq!(out, vec![0.5, -0.5]);
        decode(&i32::MIN.to_le_bytes(), SampleFormat::I32, &mut out);
        assert_eq!(out, vec![-1.]);
        decode(&[1, 2, 3], SampleFormat::F32, &mut out);
        assert!(out.is_empty());
        assert_eq!(SampleFormat::from_wave(true, 32), Some(SampleFormat::F32));
        assert_eq!(SampleFormat::from_wave(true, 64), None);
        assert_eq!(SampleFormat::from_wave(false, 8), None);
    }
}
