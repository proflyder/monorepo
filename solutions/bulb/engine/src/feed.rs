use bulb::{Scene, spectrum::Spectrum};
use std::collections::VecDeque;

pub const BANDS: usize = 128;
pub const WAVE_BANDS: usize = 64;
pub const CONTROLS: usize = 10;
pub const STEP_SECS: f64 = 0.01;
pub const PREFILL: usize = 8;
pub const LIMIT: usize = 40;
const WAVE_DELAY: f64 = 0.5;
const WAVE_FADE: f64 = 1.4;

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Bands(Box<[f32; BANDS]>),
    Features([f32; CONTROLS]),
    Station([f32; CONTROLS], Box<[f32; WAVE_BANDS]>),
    Reset,
}

#[must_use]
pub fn dequantize(frame: &[u8; CONTROLS]) -> [f32; CONTROLS] {
    frame.map(|q| f32::from(q) / 255.)
}

#[must_use]
pub fn dequantize_bands(frame: &[u8; WAVE_BANDS]) -> [f32; WAVE_BANDS] {
    frame.map(|q| f32::from(q) / 255.)
}

type Queued = ([f32; CONTROLS], Option<Box<[f32; WAVE_BANDS]>>);

pub struct Feed {
    spectrum: Spectrum,
    pending: Option<[f32; CONTROLS]>,
    queue: VecDeque<Queued>,
    primed: bool,
    raw: [f32; WAVE_BANDS],
    wave: [f32; WAVE_BANDS],
    bands_at: Option<f64>,
    wave_at: Option<f64>,
    live_at: Option<f64>,
    pub band_frames: u64,
    pub station_band_frames: u64,
    pub live_ticks: u64,
}

impl Default for Feed {
    fn default() -> Self {
        Self::new()
    }
}

#[must_use]
pub fn wave_fade(age: f64) -> f32 {
    if !age.is_finite() || age <= WAVE_DELAY {
        return 1.;
    }
    let x = (age - WAVE_DELAY) / WAVE_FADE;
    if x >= 1. {
        0.
    } else {
        (1. - x * x * (3. - 2. * x)) as f32
    }
}

const STATION_LEVEL_FLOOR: f32 = 0.02;

fn band_from_control(control: f32, gain: f32) -> f32 {
    let c = control.clamp(0., 0.999);
    let x = -(1. - c).ln() / gain;
    x / (1. + x)
}

#[must_use]
pub fn station_columns(controls: &[f32; CONTROLS], tick: u64) -> [f32; WAVE_BANDS] {
    let low = band_from_control(controls[0], 4.2);
    let body = band_from_control(controls[1], 4.2);
    let air = band_from_control(controls[2], 5.6);
    let level = band_from_control(controls[3], 3.1);
    let tone = controls[4].clamp(0., 1.);
    let flux = controls[6].clamp(0., 1.);
    let mut columns = [0.; WAVE_BANDS];
    if level < STATION_LEVEL_FLOOR {
        return columns;
    }
    let mid = (body + air) * 0.5;
    let anchors = [(0., low), (16., body), (30., mid), (50., air), (63., air)];
    let phase = tick as f32 * 0.09;
    for (i, column) in columns.iter_mut().enumerate() {
        let x = i as f32;
        let k = anchors
            .windows(2)
            .position(|w| x <= w[1].0)
            .unwrap_or(anchors.len() - 2);
        let ((x0, y0), (x1, y1)) = (anchors[k], anchors[k + 1]);
        let t = ((x - x0) / (x1 - x0)).clamp(0., 1.);
        let envelope = y0 + (y1 - y0) * t;
        let centre = tone * 63.;
        let lift = 1. + 0.35 * (-((x - centre) / 18.).powi(2)).exp();
        let ripple = 0.72
            + 0.18 * (x * 0.83 + phase).sin()
            + 0.1 * (x * 2.27 - phase * 1.7).sin() * (0.4 + flux);
        let b = (envelope.max(level * 0.6) * lift * ripple * (1. + flux * 0.5)).clamp(0., 0.95);
        *column = b / (1. - b);
    }
    columns
}

impl Feed {
    #[must_use]
    pub fn new() -> Self {
        Self {
            spectrum: Spectrum::default(),
            pending: None,
            queue: VecDeque::with_capacity(LIMIT + 32),
            primed: false,
            raw: [0.; WAVE_BANDS],
            wave: [0.; WAVE_BANDS],
            bands_at: None,
            wave_at: None,
            live_at: None,
            band_frames: 0,
            station_band_frames: 0,
            live_ticks: 0,
        }
    }

    pub fn accept(&mut self, input: Input, now: f64) {
        match input {
            Input::Bands(bands) => {
                for i in 0..WAVE_BANDS {
                    let l = bands[i].max(0.);
                    let r = bands[WAVE_BANDS + i].max(0.);
                    let l = if l.is_finite() { l } else { 0. };
                    let r = if r.is_finite() { r } else { 0. };
                    self.raw[i] = ((l * l + r * r) * 0.5).sqrt();
                }
                self.bands_at = Some(now);
                self.wave_at = Some(now);
                self.band_frames += 1;
                self.pending = self.spectrum.push(&bands[..]);
            }
            Input::Features(values) => self.enqueue((values, None)),
            Input::Station(values, bands) => self.enqueue((values, Some(bands))),
            Input::Reset => {
                self.queue.clear();
                self.primed = false;
                self.pending = None;
            }
        }
    }

    fn enqueue(&mut self, item: Queued) {
        self.queue.push_back(item);
        if self.queue.len() > LIMIT {
            let drop = self.queue.len() - PREFILL;
            self.queue.drain(..drop);
        }
    }

    fn next_controls(&mut self, now: f64) -> Option<[f32; CONTROLS]> {
        if let Some(v) = self.pending.take() {
            return Some(v);
        }
        self.primed = (self.primed || self.queue.len() >= PREFILL) && !self.queue.is_empty();
        let (v, bands) = if self.primed {
            self.queue.pop_front()
        } else {
            None
        }?;
        if self.bands_at.is_none_or(|t| now - t > WAVE_DELAY) {
            match bands {
                Some(bands) => {
                    self.raw = *bands;
                    self.station_band_frames += 1;
                }
                None => self.raw = station_columns(&v, self.live_ticks),
            }
            self.wave_at = Some(now);
        }
        Some(v)
    }

    pub fn step(&mut self, scene: &mut Scene, now: f64) -> bool {
        let live = if let Some(v) = self.next_controls(now) {
            scene.push_scaled(v, 1.);
            self.live_ticks += 1;
            self.live_at = Some(now);
            true
        } else {
            scene.gap();
            false
        };
        let fade = wave_fade(self.wave_at.map_or(f64::INFINITY, |t| now - t));
        for (w, raw) in self.wave.iter_mut().zip(self.raw) {
            let target = (raw / (1. + raw) * fade).clamp(0., 1.);
            *w += (target - *w) * if target > *w { 0.42 } else { 0.11 };
        }
        live
    }

    #[must_use]
    pub fn wave(&self) -> &[f32; WAVE_BANDS] {
        &self.wave
    }

    #[must_use]
    pub fn quiet_for(&self, now: f64) -> f64 {
        let last = match (self.live_at, self.bands_at) {
            (Some(a), Some(b)) => a.max(b),
            (a, b) => a.or(b).unwrap_or(f64::NEG_INFINITY),
        };
        now - last
    }

    #[must_use]
    pub fn buffered(&self) -> usize {
        self.queue.len()
    }
}

pub struct Clock {
    next: Option<f64>,
    pub last_step: f64,
}

pub const MAX_CATCH_UP: u32 = 12;

impl Default for Clock {
    fn default() -> Self {
        Self {
            next: None,
            last_step: 0.,
        }
    }
}

impl Clock {
    pub fn advance(&mut self, now: f64, mut step: impl FnMut(f64)) -> u32 {
        let mut next = match self.next {
            Some(n) if now - n <= 0.25 => n,
            _ => now,
        };
        let mut steps = 0;
        while next <= now && steps < MAX_CATCH_UP {
            step(next);
            self.last_step = now;
            next += STEP_SECS;
            steps += 1;
        }
        if next < now {
            next = now;
        }
        self.next = Some(next);
        steps
    }

    pub fn reset(&mut self) {
        self.next = None;
    }

    #[must_use]
    pub fn fraction(&self, now: f64) -> f32 {
        ((now - self.last_step) / STEP_SECS).clamp(0., 1.) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        Scene::new()
    }

    #[test]
    fn station_frames_wait_for_prefill_then_play_one_per_tick() {
        let mut feed = Feed::new();
        let mut s = scene();
        for _ in 0..PREFILL - 1 {
            feed.accept(Input::Features([0.5; CONTROLS]), 0.);
        }
        assert!(!feed.step(&mut s, 0.));
        feed.accept(Input::Features([0.5; CONTROLS]), 0.);
        let live: usize = (0..20).map(|_| usize::from(feed.step(&mut s, 0.))).sum();
        assert_eq!(live, PREFILL);
        assert_eq!(s.live_ticks_ago(), (20 - PREFILL) as u32);
        assert!(s.gain() > 0.);
    }

    #[test]
    fn overflow_trims_to_prefill_and_reset_drops_everything() {
        let mut feed = Feed::new();
        for _ in 0..=LIMIT {
            feed.accept(Input::Features([0.1; CONTROLS]), 0.);
        }
        assert_eq!(feed.buffered(), PREFILL);
        feed.accept(Input::Reset, 0.);
        assert_eq!(feed.buffered(), 0);
        assert!(!feed.step(&mut scene(), 0.));
    }

    #[test]
    fn bands_feed_the_spectrum_like_the_wallpaper() {
        let mut feed = Feed::new();
        let mut s = scene();
        let mut live = 0;
        for i in 0..200 {
            let mut bands = Box::new([0f32; BANDS]);
            let level = if i % 15 < 3 { 0.9 } else { 0.05 };
            bands[..8].fill(level);
            bands[64..72].fill(level);
            feed.accept(Input::Bands(bands), f64::from(i) / 30.);
            for _ in 0..3 {
                if feed.step(&mut s, f64::from(i) / 30.) {
                    live += 1;
                }
            }
        }
        assert!(live > 0);
        assert!(feed.wave()[0] > 0.);
        assert_eq!(feed.band_frames, 200);
        let u = s.sample(2., 1.);
        assert!(u.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn station_frames_move_the_wave() {
        let mut feed = Feed::new();
        let mut s = scene();
        let frame = [0.55, 0.6, 0.35, 0.5, 0.4, 0.3, 0.4, 0., 0., 0.];
        for i in 0..60 {
            feed.accept(Input::Features(frame), 0.);
            feed.step(&mut s, f64::from(i) * STEP_SECS);
        }
        let wave = feed.wave();
        let max = wave.iter().copied().fold(0f32, f32::max);
        let min = wave.iter().copied().fold(1f32, f32::min);
        assert!(max > 0.2, "{max}");
        assert!(max - min > 0.05, "{min} {max}");
        assert_eq!(feed.band_frames, 0);
    }

    #[test]
    fn station_bands_drive_the_wave_like_local_bands() {
        let mut local = Feed::new();
        let mut station = Feed::new();
        let mut s = scene();
        let mut level = [0f32; WAVE_BANDS];
        level[..8].fill(0.8);
        level[40..44].fill(0.5);
        let mut stereo = Box::new([0f32; BANDS]);
        stereo[..WAVE_BANDS].copy_from_slice(&level);
        stereo[WAVE_BANDS..].copy_from_slice(&level);
        for i in 0..60 {
            let now = f64::from(i) * STEP_SECS;
            local.accept(Input::Bands(stereo.clone()), now);
            local.step(&mut s, now);
            station.accept(Input::Station([0.5; CONTROLS], Box::new(level)), 0.);
            station.step(&mut s, now);
        }
        assert!(station.station_band_frames > 0);
        assert_eq!(station.band_frames, 0);
        for (a, b) in local.wave().iter().zip(station.wave()) {
            assert!((a - b).abs() < 0.02, "{a} {b}");
        }
        assert!(station.wave()[2] > station.wave()[20] + 0.2);
        assert!(station.wave()[41] > station.wave()[30] + 0.1);
    }

    #[test]
    fn local_bands_win_over_station_bands() {
        let mut feed = Feed::new();
        let mut s = scene();
        let mut stereo = Box::new([0f32; BANDS]);
        stereo[10] = 0.9;
        stereo[WAVE_BANDS + 10] = 0.9;
        for i in 0..PREFILL + 5 {
            feed.accept(Input::Bands(stereo.clone()), 0.);
            feed.accept(
                Input::Station([0.5; CONTROLS], Box::new([0.7; WAVE_BANDS])),
                0.,
            );
            feed.step(&mut s, i as f64 * STEP_SECS);
        }
        assert_eq!(feed.station_band_frames, 0);
        assert!(feed.wave()[10] > feed.wave()[30] + 0.1);
    }

    #[test]
    fn silent_station_frames_keep_the_wave_flat() {
        let mut feed = Feed::new();
        let mut s = scene();
        for i in 0..60 {
            feed.accept(Input::Features([0.; CONTROLS]), 0.);
            feed.step(&mut s, f64::from(i) * STEP_SECS);
        }
        assert!(feed.wave().iter().all(|w| *w < 1e-6));
    }

    #[test]
    fn wave_fades_after_half_a_second() {
        assert!((wave_fade(0.2) - 1.).abs() < 1e-6);
        assert!(wave_fade(1.2) > 0. && wave_fade(1.2) < 1.);
        assert!(wave_fade(2.) < 1e-6);
        assert!(wave_fade(f64::INFINITY) > 0.99);
    }

    #[test]
    fn fixed_step_clock_catches_up_at_most_twelve() {
        let mut c = Clock::default();
        let mut n = 0;
        assert_eq!(c.advance(1., |_| n += 1), 1);
        assert_eq!(c.advance(1.2, |_| n += 1), 12);
        assert_eq!(c.advance(5., |_| n += 1), 1);
        assert_eq!(n, 14);
    }

    #[test]
    fn dequantize_maps_full_scale() {
        let mut f = [0u8; CONTROLS];
        f[0] = 255;
        f[7] = 1;
        let v = dequantize(&f);
        assert!((v[0] - 1.).abs() < 1e-6);
        assert!(v[7] > 0.);
    }
}
