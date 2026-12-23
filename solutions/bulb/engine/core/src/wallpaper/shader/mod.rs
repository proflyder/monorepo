use super::{FrameContext, Signal, Slots, Wallpaper};
use crate::config::Shader as ShaderConfig;
use crate::feed::{CONTROLS, WAVE_BANDS};
use crate::render::pipeline_with;
use crate::render::ring::Uniform;
use std::path::Path;
use wgpu as w;

pub const PRELUDE: &str = include_str!("prelude.wgsl");
pub const DEFAULT: &str = include_str!("default.wgsl");
pub const ENTRY: &str = "fs_main";

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShaderUniform {
    pub resolution: [f32; 2],
    pub time: f32,
    pub dpr: f32,
    pub levels: [f32; 4],
    pub pulse: [f32; 4],
    pub accent: [f32; 4],
    pub bands: [[f32; 4]; WAVE_BANDS / 4],
}

#[must_use]
pub fn shader_uniform(frame: &FrameContext, accent: [f32; 3]) -> ShaderUniform {
    let s = frame.signal;
    let mut bands = [[0f32; 4]; WAVE_BANDS / 4];
    for (i, b) in s.bands.iter().enumerate() {
        bands[i / 4][i % 4] = *b;
    }
    let v = frame.viewport;
    ShaderUniform {
        resolution: [v.width as f32, v.height as f32],
        time: frame.now as f32,
        dpr: v.dpr,
        levels: [s.level, s.low, s.mid, s.high],
        pulse: [
            s.beat,
            if s.live { 1. } else { 0. },
            frame.progress.map_or(-1., |p| p.clamp(0., 1.)),
            frame.scene_time as f32,
        ],
        accent: [accent[0], accent[1], accent[2], 1.],
        bands,
    }
}

#[must_use]
pub fn source(fragment: &str) -> String {
    format!("{PRELUDE}\n{fragment}")
}

struct View {
    pipeline: w::RenderPipeline,
    buffer: Uniform,
    bindings: Vec<w::BindGroup>,
}

pub struct ShaderWallpaper {
    fragment: String,
    origin: String,
    views: Slots<View>,
}

fn read_fragment(file: Option<&Path>) -> (String, String) {
    let Some(path) = file else {
        return (DEFAULT.into(), "built-in".into());
    };
    match std::fs::read_to_string(path) {
        Ok(text) => (text, path.display().to_string()),
        Err(e) => {
            crate::logfile::error(&format!(
                "shader wallpaper {}: {e}, using the built-in shader",
                path.display()
            ));
            (DEFAULT.into(), "built-in".into())
        }
    }
}

fn build(device: &w::Device, format: w::TextureFormat, fragment: &str) -> Option<View> {
    let entries = w::BindGroupLayoutEntry {
        binding: 0,
        visibility: w::ShaderStages::VERTEX_FRAGMENT,
        ty: w::BindingType::Buffer {
            ty: w::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let group = device.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
        label: Some("shader wallpaper"),
        entries: &[entries],
    });
    let layout = device.create_pipeline_layout(&w::PipelineLayoutDescriptor {
        label: Some("shader wallpaper"),
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    let scope = device.push_error_scope(w::ErrorFilter::Validation);
    let p = pipeline_with(
        device,
        format,
        &source(fragment),
        ("wallpaper_vs", ENTRY),
        None,
        w::PrimitiveTopology::TriangleList,
        Some(&layout),
    );
    if let Some(e) = pollster::block_on(scope.pop()) {
        crate::logfile::error(&format!("shader wallpaper: {e}"));
        return None;
    }
    let buffer = Uniform::new(device, size_of::<ShaderUniform>() as u64, "shader");
    let bindings = buffer.bind(|b| {
        device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("shader wallpaper"),
            layout: &group,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: b.as_entire_binding(),
            }],
        })
    });
    Some(View {
        pipeline: p,
        buffer,
        bindings,
    })
}

impl ShaderWallpaper {
    #[must_use]
    pub fn new(fragment: String, origin: String) -> Self {
        Self {
            fragment,
            origin,
            views: Slots::default(),
        }
    }

    #[must_use]
    pub fn from_config(config: &ShaderConfig) -> Self {
        let (fragment, origin) = read_fragment(config.file.as_deref());
        Self::new(fragment, origin)
    }

    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }
}

impl Wallpaper for ShaderWallpaper {
    fn name(&self) -> &str {
        super::SHADER
    }

    fn step(&mut self, _controls: Option<[f32; CONTROLS]>, _signal: &Signal) {}

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> anyhow::Result<usize> {
        let view = if let Some(view) = build(device, format, &self.fragment) {
            view
        } else {
            self.fragment = DEFAULT.into();
            self.origin = "built-in".into();
            build(device, format, DEFAULT)
                .ok_or_else(|| anyhow::anyhow!("built-in shader failed to build"))?
        };
        Ok(self.views.insert(view))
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
        let accent = self.accent();
        let Some(view) = self.views.get_mut(slot) else {
            return;
        };
        let u = shader_uniform(frame, accent);
        let i = view.buffer.write(queue, bytemuck::bytes_of(&u));
        pass.set_pipeline(&view.pipeline);
        pass.set_bind_group(0, &view.bindings[i], &[]);
        pass.draw(0..3, 0..1);
    }

    fn submitted(&mut self, slot: usize) {
        if let Some(view) = self.views.get(slot) {
            view.buffer.submitted();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Viewport;

    #[test]
    fn uniform_layout_matches_the_prelude() {
        assert_eq!(size_of::<ShaderUniform>(), 16 * 4 + 16 * 16);
        let mut signal = Signal::default();
        let mut bands = [0.; WAVE_BANDS];
        bands[5] = 0.5;
        signal.update(&bands, true);
        let frame = FrameContext {
            viewport: Viewport {
                width: 800,
                height: 600,
                dpr: 2.,
            },
            now: 3.,
            scene_time: 1.5,
            signal: &signal,
            progress: Some(1.4),
        };
        let u = shader_uniform(&frame, [0.1, 0.2, 0.3]);
        assert_eq!(u.resolution, [800., 600.]);
        assert!((u.bands[1][1] - 0.5).abs() < 1e-6);
        assert_eq!(u.pulse[1..], [1., 1., 1.5]);
        assert_eq!(u.accent, [0.1, 0.2, 0.3, 1.]);
    }

    #[test]
    fn missing_file_falls_back_to_built_in() {
        let w = ShaderWallpaper::from_config(&ShaderConfig {
            file: Some("/nonexistent/wallpaper.wgsl".into()),
        });
        assert_eq!(w.origin(), "built-in");
    }
}
