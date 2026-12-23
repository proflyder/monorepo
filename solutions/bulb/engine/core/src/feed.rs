use crate::audio::features::Features;
use std::collections::VecDeque;

pub const BANDS: usize = 128;
pub const WAVE_BANDS: usize = 64;
pub const CONTROLS: usize = 10;
pub const STEP_SECS: f64 = 0.01;
pub const PREFILL: usize = 8;
pub const LIMIT: usize = 40;
const WAVE_DELAY: f64 = 0.5;
const WAVE_FADE: f64 = 1.4;
pub const STATION_PEAK_TARGET: f32 = 1. + STATION_PEAK_TARGET_DB / 60.;
const STATION_PEAK_TARGET_DB: f32 = -26.;
const STATION_RELEASE_PER_FRAME: f32 = 2. / 60. * STEP_SECS as f32;

#[derive(Clone, Copy, Debug, Default)]
pub struct StationLevel {
    peak: f32,
}

impl StationLevel {
    pub fn apply(&mut self, bands: &mut [f32; WAVE_BANDS]) {
        let loudest = bands.iter().copied().fold(0., f32::max);
        self.peak = (self.peak - STATION_RELEASE_PER_FRAME).max(loudest);
        let offset = (STATION_PEAK_TARGET - self.peak).min(0.);
        for band in bands.iter_mut() {
            *band = (*band + offset).max(0.);
        }
    }

    pub fn reset(&mut self) {
        self.peak = 0.;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Bands(Box<[f32; BANDS]>),
    Features([f32; CONTROLS]),
    Station([f32; CONTROLS], Box<[f32; WAVE_BANDS]>),
    Level(f32),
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
    spectrum: Features,
    pending: Option<[f32; CONTROLS]>,
    queue: VecDeque<Queued>,
    primed: bool,
    raw: [f32; WAVE_BANDS],
    wave: [f32; WAVE_BANDS],
    bands_at: Option<f64>,
    wave_at: Option<f64>,
    live_at: Option<f64>,
    station_level: StationLevel,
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

impl Feed {
    #[must_use]
    pub fn new() -> Self {
        Self {
            spectrum: Features::default(),
            pending: None,
            queue: VecDeque::with_capacity(LIMIT + 32),
            primed: false,
            raw: [0.; WAVE_BANDS],
            wave: [0.; WAVE_BANDS],
            bands_at: None,
            wave_at: None,
            live_at: None,
            station_level: StationLevel::default(),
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
            Input::Level(_) => {}
            Input::Reset => {
                self.queue.clear();
                self.primed = false;
                self.pending = None;
                self.station_level.reset();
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
            if let Some(mut bands) = bands {
                self.station_level.apply(&mut bands);
                self.raw = *bands;
                self.station_band_frames += 1;
            } else {
                self.raw = [0.; WAVE_BANDS];
            }
            self.wave_at = Some(now);
        }
        Some(v)
    }

    pub fn step(&mut self, now: f64) -> Option<[f32; CONTROLS]> {
        let controls = self.next_controls(now);
        if controls.is_some() {
            self.live_ticks += 1;
            self.live_at = Some(now);
        }
        let fade = wave_fade(self.wave_at.map_or(f64::INFINITY, |t| now - t));
        for (w, raw) in self.wave.iter_mut().zip(self.raw) {
            let target = (raw / (1. + raw) * fade).clamp(0., 1.);
            *w += (target - *w) * if target > *w { 0.42 } else { 0.11 };
        }
        controls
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
pub const MAX_GAP: f64 = 0.25;

impl Default for Clock {
    fn default() -> Self {
        Self {
            next: None,
            last_step: 0.,
        }
    }
}

impl Clock {
    pub fn advance(&mut self, now: f64, frame: f64, mut step: impl FnMut(f64)) -> u32 {
        let catch_up = MAX_CATCH_UP.max((1.5 * frame / STEP_SECS).ceil() as u32);
        let mut next = match self.next {
            Some(n) if now - n <= MAX_GAP.max(2. * frame) => n,
            _ => now,
        };
        let mut steps = 0;
        while next <= now && steps < catch_up {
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

    fn scene() -> Vec<bool> {
        Vec::new()
    }

    fn drive(feed: &mut Feed, ticks: &mut Vec<bool>, now: f64) -> bool {
        let live = feed.step(now).is_some();
        ticks.push(live);
        live
    }

    fn ticks_since_live(ticks: &[bool]) -> usize {
        ticks.iter().rev().take_while(|live| !**live).count()
    }

    #[test]
    fn station_frames_wait_for_prefill_then_play_one_per_tick() {
        let mut feed = Feed::new();
        let mut s = scene();
        for _ in 0..PREFILL - 1 {
            feed.accept(Input::Features([0.5; CONTROLS]), 0.);
        }
        assert!(!drive(&mut feed, &mut s, 0.));
        feed.accept(Input::Features([0.5; CONTROLS]), 0.);
        let live: usize = (0..20)
            .map(|_| usize::from(drive(&mut feed, &mut s, 0.)))
            .sum();
        assert_eq!(live, PREFILL);
        assert_eq!(ticks_since_live(&s), 20 - PREFILL);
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
        assert!(!drive(&mut feed, &mut scene(), 0.));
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
                if drive(&mut feed, &mut s, f64::from(i) / 30.) {
                    live += 1;
                }
            }
        }
        assert!(live > 0);
        assert!(feed.wave()[0] > 0.);
        assert_eq!(feed.band_frames, 200);
    }

    #[test]
    fn station_frames_without_bands_drive_the_blob_but_keep_the_wave_flat() {
        let mut feed = Feed::new();
        let mut s = scene();
        let frame = [0.55, 0.6, 0.35, 0.5, 0.4, 0.3, 0.4, 0., 0., 0.];
        let mut live = 0;
        for i in 0..60 {
            feed.accept(Input::Features(frame), 0.);
            feed.accept(Input::Level(-20.), 0.);
            if drive(&mut feed, &mut s, f64::from(i) * STEP_SECS) {
                live += 1;
            }
        }
        assert!(live > 40, "{live}");
        assert!(feed.wave().iter().all(|w| *w < 1e-6));
        assert_eq!(feed.band_frames, 0);
        assert_eq!(feed.station_band_frames, 0);
    }

    #[test]
    fn station_bands_drive_the_wave_like_local_bands() {
        let mut local = Feed::new();
        let mut station = Feed::new();
        let mut s = scene();
        let mut level = [0f32; WAVE_BANDS];
        level[..8].fill(0.8);
        level[40..44].fill(0.7);
        let heard = level.map(|v| (v - (0.8 - STATION_PEAK_TARGET)).max(0.));
        let mut stereo = Box::new([0f32; BANDS]);
        stereo[..WAVE_BANDS].copy_from_slice(&heard);
        stereo[WAVE_BANDS..].copy_from_slice(&heard);
        for i in 0..60 {
            let now = f64::from(i) * STEP_SECS;
            local.accept(Input::Bands(stereo.clone()), now);
            drive(&mut local, &mut s, now);
            station.accept(Input::Station([0.5; CONTROLS], Box::new(level)), 0.);
            drive(&mut station, &mut s, now);
        }
        assert!(station.station_band_frames > 0);
        assert_eq!(station.band_frames, 0);
        for (a, b) in local.wave().iter().zip(station.wave()) {
            assert!((a - b).abs() < 0.02, "{a} {b}");
        }
        assert!(station.wave()[2] > station.wave()[20] + 0.2);
        assert!(station.wave()[41] > station.wave()[30] + 0.05);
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
            drive(&mut feed, &mut s, i as f64 * STEP_SECS);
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
            drive(&mut feed, &mut s, f64::from(i) * STEP_SECS);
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
        assert_eq!(c.advance(1., 0.03, |_| n += 1), 1);
        assert_eq!(c.advance(1.2, 0.03, |_| n += 1), 12);
        assert_eq!(c.advance(5., 0.03, |_| n += 1), 1);
        assert_eq!(n, 14);
    }

    #[test]
    fn low_frame_rates_keep_musical_time() {
        for fps in [1, 2, 5, 8, 10, 30, 60] {
            let frame = 1. / f64::from(fps);
            let mut clock = Clock::default();
            let mut steps = 0;
            for i in 0..=10 * fps {
                clock.advance(1. + f64::from(i) * frame, frame, |_| steps += 1);
            }
            assert!((998..=1002).contains(&steps), "{fps} fps: {steps} steps");
        }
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
