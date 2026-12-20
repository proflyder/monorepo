pub mod layout;
pub mod render;

use super::{FrameContext, Signal, Slots, Wallpaper};
use crate::config::Scene as SceneConfig;
use crate::feed::CONTROLS;
use bulb::{Look, Scene};
use render::{Frame, Renderer};
use wgpu as w;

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
    fn name(&self) -> &'static str {
        super::BULB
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

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> usize {
        self.views.insert(Renderer::new(device, format))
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
        let Some(renderer) = self.views.get(slot) else {
            return;
        };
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
        renderer.draw(queue, pass, &draw);
    }
}
