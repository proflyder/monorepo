pub mod bulb;
pub mod shader;

use crate::config::Config;
use crate::feed::{CONTROLS, WAVE_BANDS};
use crate::stage::Viewport;
use wgpu as w;

pub const DEFAULT_ACCENT: [f32; 3] = [167. / 255., 120. / 255., 1.];
pub const BULB: &str = "bulb";
pub const SHADER: &str = "shader";
pub const NAMES: [&str; 2] = [BULB, SHADER];

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub bands: [f32; WAVE_BANDS],
    pub level: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub beat: f32,
    pub live: bool,
    low_average: f32,
}

impl Default for Signal {
    fn default() -> Self {
        Self {
            bands: [0.; WAVE_BANDS],
            level: 0.,
            low: 0.,
            mid: 0.,
            high: 0.,
            beat: 0.,
            live: false,
            low_average: 0.,
        }
    }
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len() as f32
}

impl Signal {
    pub fn update(&mut self, bands: &[f32; WAVE_BANDS], live: bool) {
        self.bands = *bands;
        self.live = live;
        self.level = mean(bands);
        self.low = mean(&bands[..8]);
        self.mid = mean(&bands[8..32]);
        self.high = mean(&bands[32..]);
        let onset = self.low > self.low_average * 1.3 + 0.05;
        self.low_average += (self.low - self.low_average) * 0.02;
        self.beat = if onset { 1. } else { self.beat * 0.9 };
    }
}

pub struct FrameContext<'a> {
    pub viewport: Viewport,
    pub now: f64,
    pub scene_time: f32,
    pub signal: &'a Signal,
    pub progress: Option<f32>,
}

pub trait Wallpaper {
    fn name(&self) -> &'static str;

    fn step(&mut self, controls: Option<[f32; CONTROLS]>, signal: &Signal);

    fn set_track(&mut self, _key: &str, _energetic: bool) {}

    fn accent(&self) -> [f32; 3] {
        DEFAULT_ACCENT
    }

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> usize;

    fn detach(&mut self, slot: usize);

    fn resize(&mut self, _slot: usize, _viewport: Viewport) {}

    fn render(
        &mut self,
        slot: usize,
        queue: &w::Queue,
        pass: &mut w::RenderPass<'_>,
        frame: &FrameContext,
    );
}

#[must_use]
pub fn known(name: &str) -> bool {
    NAMES.contains(&name)
}

#[must_use]
pub fn build(name: &str, config: &Config) -> Box<dyn Wallpaper> {
    match name {
        SHADER => Box::new(shader::ShaderWallpaper::from_config(&config.shader)),
        _ => Box::new(bulb::BulbWallpaper::new(&config.scene)),
    }
}

pub struct Slots<T> {
    items: Vec<Option<T>>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

impl<T> Slots<T> {
    pub fn insert(&mut self, item: T) -> usize {
        if let Some(i) = self.items.iter().position(Option::is_none) {
            self.items[i] = Some(item);
            i
        } else {
            self.items.push(Some(item));
            self.items.len() - 1
        }
    }

    pub fn remove(&mut self, id: usize) {
        if let Some(slot) = self.items.get_mut(id) {
            *slot = None;
        }
    }

    #[must_use]
    pub fn get(&self, id: usize) -> Option<&T> {
        self.items.get(id).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, id: usize) -> Option<&mut T> {
        self.items.get_mut(id).and_then(Option::as_mut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_splits_bands_and_flags_onsets() {
        let mut s = Signal::default();
        let quiet = [0.; WAVE_BANDS];
        for _ in 0..50 {
            s.update(&quiet, false);
        }
        assert!(s.beat < 1e-3);
        let mut kick = [0.; WAVE_BANDS];
        kick[..8].fill(0.8);
        s.update(&kick, true);
        assert!((s.beat - 1.).abs() < 1e-6);
        assert!((s.low - 0.8).abs() < 1e-6);
        assert!((s.level - 0.1).abs() < 1e-6);
        assert!(s.mid.abs() < 1e-6 && s.high.abs() < 1e-6);
        for _ in 0..400 {
            s.update(&kick, true);
        }
        assert!(s.beat < 0.1, "{}", s.beat);
    }

    #[test]
    fn slots_reuse_freed_ids() {
        let mut slots = Slots::default();
        let a = slots.insert(1);
        let b = slots.insert(2);
        slots.remove(a);
        assert_eq!(slots.insert(3), a);
        assert_eq!(slots.get(b), Some(&2));
        assert_eq!(slots.get(a), Some(&3));
    }

    #[test]
    fn every_name_builds() {
        let config = Config::default();
        for name in NAMES {
            assert!(known(name));
            assert_eq!(build(name, &config).name(), name);
        }
        assert!(!known("aquarium"));
    }
}
