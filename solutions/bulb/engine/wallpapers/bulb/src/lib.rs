#[cfg(test)]
mod glsl;
pub mod layout;
#[cfg(test)]
mod parity;
pub mod render;

use bulb::{Look, Scene};
use render::{Frame, Renderer};
use serde::Deserialize;
use wallpaper_engine::config::Config;
use wallpaper_engine::feed::CONTROLS;
use wallpaper_engine::wallpaper::{Entry, FrameContext, Signal, Slots, Wallpaper};
use wgpu as w;

pub const NAME: &str = "bulb";
pub const SECTION: &str = "scene";

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SceneConfig {
    pub black_background: bool,
    pub reflections: bool,
}

impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            black_background: false,
            reflections: true,
        }
    }
}

fn build(config: &Config) -> Box<dyn Wallpaper> {
    Box::new(BulbWallpaper::new(&config.section(SECTION)))
}

#[must_use]
pub fn entry() -> Entry {
    Entry::new(NAME, build).with_section::<SceneConfig>(SECTION)
}

#[must_use]
pub fn wallpaper_look() -> Look {
    Look {
        glow: 1.08,
        clarity: 0.43,
        reflections: 1.,
        ..Look::default()
    }
}

pub fn push_controls(scene: &mut Scene, controls: Option<[f32; CONTROLS]>) -> bool {
    if let Some(v) = controls {
        scene.push_scaled(v, 1.);
        true
    } else {
        scene.gap();
        false
    }
}

pub struct BulbWallpaper {
    scene: Scene,
    config: SceneConfig,
    views: Slots<Renderer>,
}

impl BulbWallpaper {
    #[must_use]
    pub fn new(config: &SceneConfig) -> Self {
        let mut scene = Scene::new();
        scene.look = wallpaper_look();
        if !config.reflections {
            scene.look.reflections = 0.;
        }
        Self {
            scene,
            config: config.clone(),
            views: Slots::default(),
        }
    }

    #[must_use]
    pub fn palette(&self) -> [f32; 9] {
        self.scene.palette()
    }
}

impl Wallpaper for BulbWallpaper {
    fn name(&self) -> &str {
        NAME
    }

    fn step(&mut self, controls: Option<[f32; CONTROLS]>, _signal: &Signal) {
        push_controls(&mut self.scene, controls);
    }

    fn set_track(&mut self, key: &str, energetic: bool) {
        self.scene.set_track(
            bulb::pipeline::track_seed(key.as_bytes()),
            bulb::pipeline::track_energy(energetic, 0.5),
        );
    }

    fn accent(&self) -> [f32; 3] {
        let p = self.scene.palette();
        [p[6], p[7], p[8]]
    }

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> anyhow::Result<usize> {
        Ok(self.views.insert(Renderer::new(device, format)))
    }

    fn detach(&mut self, slot: usize) {
        self.views.remove(slot);
    }

    fn render(
        &mut self,
        slot: usize,
        queue: &w::Queue,
        pass: &mut w::RenderPass<'_>,
        frame: &FrameContext,
    ) {
        if self.views.get(slot).is_none() {
            return;
        }
        let v = frame.viewport;
        let geo = layout::layout(v);
        let tide = self.scene.sample(frame.scene_time, 1.);
        let spill = self
            .config
            .reflections
            .then(|| bulb::spill(&tide, geo.spill));
        let wave = layout::wave_uniform(
            geo.wave,
            v.dpr,
            &frame.signal.bands,
            self.scene.palette(),
            frame.progress,
        );
        let draw = Frame {
            size: (v.width, v.height),
            stage: layout::stage_uniform(v, frame.now, self.config.black_background),
            tide: &tide,
            spill: spill.as_ref(),
            orb: geo.orb,
            wave: &wave,
        };
        if let Some(renderer) = self.views.get_mut(slot) {
            renderer.draw(queue, pass, &draw);
        }
    }

    fn submitted(&mut self, slot: usize) {
        if let Some(renderer) = self.views.get(slot) {
            renderer.submitted();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallpaper_engine::audio::features::{self, Features};
    use wallpaper_engine::feed::{BANDS, Feed, Input, PREFILL, WAVE_BANDS};
    use wallpaper_engine::wallpaper::Registry;

    #[test]
    fn engine_features_match_bulb_spectrum() {
        let mut ours = Features::default();
        let mut theirs = bulb::spectrum::Spectrum::default();
        for i in 0..300u32 {
            let input: Vec<f32> = (0..BANDS)
                .map(|b| ((i * 7 + b as u32 * 13) % 97) as f32 / 31. - 0.4)
                .collect();
            assert_eq!(ours.push(&input), theirs.push(&input));
        }
        assert_eq!(ours.push(&[0.; 3]), theirs.push(&[0.; 3]));
        for (rate, size) in [(48_000, 2048), (44_100, 2048), (16_000, 1024)] {
            assert_eq!(
                features::band_edges(rate, size),
                bulb::audio::band_edges(rate, size)
            );
        }
        for a in [-1., 0., 1e-4, 0.01, 0.5, 1., 4., f32::NAN] {
            assert_eq!(
                features::band_level(a).to_bits(),
                bulb::audio::band_level(a).to_bits()
            );
        }
        assert_eq!(features::LOW_HZ, bulb::audio::SPECTRUM_LOW_HZ);
        assert_eq!(features::HIGH_HZ, bulb::audio::SPECTRUM_HIGH_HZ);
        assert_eq!(WAVE_BANDS, bulb::audio::SPECTRUM_BANDS);
    }

    #[test]
    fn feed_drives_the_scene() {
        let mut feed = Feed::new();
        let mut scene = Scene::new();
        for _ in 0..PREFILL {
            feed.accept(Input::Features([0.5; CONTROLS]), 0.);
        }
        let live = (0..20)
            .filter(|_| push_controls(&mut scene, feed.step(0.)))
            .count();
        assert_eq!(live, PREFILL);
        assert_eq!(scene.live_ticks_ago(), (20 - PREFILL) as u32);
        assert!(scene.gain() > 0.);
        assert!(scene.sample(2., 1.).iter().all(|x| x.is_finite()));
    }

    #[test]
    fn registers_with_its_scene_section() {
        let registry = Registry::core().register(entry()).with_default(NAME);
        assert_eq!(registry.default_name(), NAME);
        let config = Config::parse("[scene]\nreflections = false\n").unwrap();
        registry.check(&config).unwrap();
        let scene: SceneConfig = config.section(SECTION);
        assert!(!scene.reflections && !scene.black_background);
        assert_eq!(registry.build("", &config).name(), NAME);
        let bad = Config::parse("[scene]\nreflection = false\n").unwrap();
        assert!(registry.check(&bad).is_err());
    }
}
