use crate::hud::paint::Panel;
use crate::stage::{PanelUniform, Px, StageUniform, WaveUniform};
use wgpu as w;

pub const TIDE: &str = include_str!("../../../shaders/tide.wgsl");
pub const SPILL: &str = include_str!("../../../shaders/spill.wgsl");
pub const STAGE: &str = include_str!("stage.wgsl");
pub const WAVE: &str = include_str!("wave.wgsl");
pub const PANEL: &str = include_str!("panel.wgsl");
pub const DISC_VERTICES: u32 = 72;
pub const PANELS: usize = 3;

pub struct Frame<'a> {
    pub size: (u32, u32),
    pub stage: StageUniform,
    pub tide: &'a [f32; 64],
    pub spill: Option<&'a [f32; 64]>,
    pub orb: Px,
    pub wave: &'a WaveUniform,
    pub panels: [Option<Place>; PANELS],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    pub pulse: f32,
}

struct PanelGpu {
    uniform: w::Buffer,
    bindings: w::BindGroup,
    size: (u32, u32),
    _base: w::Texture,
    _pulse: w::Texture,
    origin: (f32, f32),
    period: Option<f32>,
}

pub struct Renderer {
    background: w::RenderPipeline,
    vignette: w::RenderPipeline,
    spill: w::RenderPipeline,
    tide: w::RenderPipeline,
    wave: w::RenderPipeline,
    panel: w::RenderPipeline,
    stage_buf: w::Buffer,
    tide_buf: w::Buffer,
    spill_buf: w::Buffer,
    wave_buf: w::Buffer,
    stage_bg: w::BindGroup,
    vignette_bg: w::BindGroup,
    tide_bg: w::BindGroup,
    spill_bg: w::BindGroup,
    wave_bg: w::BindGroup,
    sampler: w::Sampler,
    panels: [Option<PanelGpu>; PANELS],
}

fn pipeline(
    device: &w::Device,
    format: w::TextureFormat,
    source: &str,
    vs: &str,
    fs: &str,
    blend: Option<w::BlendState>,
    topology: w::PrimitiveTopology,
) -> w::RenderPipeline {
    let module = device.create_shader_module(w::ShaderModuleDescriptor {
        label: Some(fs),
        source: w::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fs),
        layout: None,
        vertex: w::VertexState {
            module: &module,
            entry_point: Some(vs),
            buffers: &[],
            compilation_options: w::PipelineCompilationOptions::default(),
        },
        primitive: w::PrimitiveState {
            topology,
            ..w::PrimitiveState::default()
        },
        depth_stencil: None,
        multisample: w::MultisampleState::default(),
        fragment: Some(w::FragmentState {
            module: &module,
            entry_point: Some(fs),
            targets: &[Some(w::ColorTargetState {
                format,
                blend,
                write_mask: w::ColorWrites::ALL,
            })],
            compilation_options: w::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn uniform(device: &w::Device, size: u64, label: &str) -> w::Buffer {
    device.create_buffer(&w::BufferDescriptor {
        label: Some(label),
        size,
        usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind(device: &w::Device, p: &w::RenderPipeline, buf: &w::Buffer) -> w::BindGroup {
    device.create_bind_group(&w::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &[w::BindGroupEntry {
            binding: 0,
            resource: buf.as_entire_binding(),
        }],
    })
}

#[must_use]
pub fn pick_format(formats: &[w::TextureFormat]) -> Option<w::TextureFormat> {
    formats.iter().copied().find(|f| {
        matches!(
            f,
            w::TextureFormat::Bgra8Unorm | w::TextureFormat::Rgba8Unorm
        )
    })
}

impl Renderer {
    #[must_use]
    pub fn new(device: &w::Device, format: w::TextureFormat) -> Self {
        let premul = Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let list = w::PrimitiveTopology::TriangleList;
        let background = pipeline(
            device,
            format,
            STAGE,
            "vs_main",
            "fs_background",
            None,
            list,
        );
        let vignette = pipeline(
            device,
            format,
            STAGE,
            "vs_main",
            "fs_vignette",
            premul,
            list,
        );
        let spill = pipeline(device, format, SPILL, "vs_main", "fs_main", premul, list);
        let tide = pipeline(device, format, TIDE, "vs_disc", "fs_main", premul, list);
        let wave = pipeline(device, format, WAVE, "vs_main", "fs_main", premul, list);
        let panel = pipeline(
            device,
            format,
            PANEL,
            "vs_main",
            "fs_main",
            premul,
            w::PrimitiveTopology::TriangleStrip,
        );
        let stage_buf = uniform(device, size_of::<StageUniform>() as u64, "stage");
        let tide_buf = uniform(device, 256, "tide");
        let spill_buf = uniform(device, 256, "spill");
        let wave_buf = uniform(device, size_of::<WaveUniform>() as u64, "wave");
        let sampler = device.create_sampler(&w::SamplerDescriptor {
            label: Some("panel"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..w::SamplerDescriptor::default()
        });
        Self {
            stage_bg: bind(device, &background, &stage_buf),
            vignette_bg: bind(device, &vignette, &stage_buf),
            tide_bg: bind(device, &tide, &tide_buf),
            spill_bg: bind(device, &spill, &spill_buf),
            wave_bg: bind(device, &wave, &wave_buf),
            background,
            vignette,
            spill,
            tide,
            wave,
            panel,
            stage_buf,
            tide_buf,
            spill_buf,
            wave_buf,
            sampler,
            panels: [None, None, None],
        }
    }

    fn texture(
        device: &w::Device,
        queue: &w::Queue,
        pix: Option<&tiny_skia::Pixmap>,
        size: (u32, u32),
    ) -> w::Texture {
        let (width, height) = if pix.is_some() { size } else { (1, 1) };
        let texture = device.create_texture(&w::TextureDescriptor {
            label: Some("panel"),
            size: w::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba8Unorm,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let zero = [0u8; 4];
        let data = pix.map_or(&zero[..], tiny_skia::Pixmap::data);
        queue.write_texture(
            w::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::All,
            },
            data,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            w::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    pub fn set_panel(
        &mut self,
        device: &w::Device,
        queue: &w::Queue,
        slot: usize,
        panel: Option<&Panel>,
    ) {
        let Some(panel) = panel else {
            self.panels[slot] = None;
            return;
        };
        let size = panel.size();
        let base = Self::texture(device, queue, Some(&panel.base), size);
        let pulse = Self::texture(device, queue, panel.pulse.as_ref(), size);
        let uniform = uniform(device, size_of::<PanelUniform>() as u64, "panel");
        let layout = self.panel.get_bind_group_layout(0);
        let base_view = base.create_view(&w::TextureViewDescriptor::default());
        let pulse_view = pulse.create_view(&w::TextureViewDescriptor::default());
        let bindings = device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("panel"),
            layout: &layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(&base_view),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::TextureView(&pulse_view),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.panels[slot] = Some(PanelGpu {
            uniform,
            bindings,
            size,
            _base: base,
            _pulse: pulse,
            origin: panel.origin,
            period: panel.period,
        });
    }

    #[must_use]
    pub fn panel_size(&self, slot: usize) -> Option<(u32, u32)> {
        self.panels[slot].as_ref().map(|p| p.size)
    }

    #[must_use]
    pub fn panel_origin(&self, slot: usize) -> Option<(f32, f32)> {
        self.panels[slot].as_ref().map(|p| p.origin)
    }

    #[must_use]
    pub fn panel_period(&self, slot: usize) -> Option<f32> {
        self.panels[slot].as_ref().and_then(|p| p.period)
    }

    pub fn draw(
        &self,
        queue: &w::Queue,
        encoder: &mut w::CommandEncoder,
        view: &w::TextureView,
        frame: &Frame,
    ) {
        queue.write_buffer(&self.stage_buf, 0, bytemuck::bytes_of(&frame.stage));
        queue.write_buffer(&self.tide_buf, 0, bytemuck::cast_slice(frame.tide));
        if let Some(spill) = frame.spill {
            queue.write_buffer(&self.spill_buf, 0, bytemuck::cast_slice(spill));
        }
        queue.write_buffer(&self.wave_buf, 0, bytemuck::bytes_of(frame.wave));
        for (slot, place) in self.panels.iter().zip(frame.panels) {
            if let (Some(p), Some(place)) = (slot, place) {
                let u = PanelUniform {
                    rect: [place.x, place.y, p.size.0 as f32, p.size.1 as f32],
                    size: [frame.size.0 as f32, frame.size.1 as f32],
                    opacity: place.opacity,
                    pulse: if p.period.is_some() { place.pulse } else { 0. },
                };
                queue.write_buffer(&p.uniform, 0, bytemuck::bytes_of(&u));
            }
        }
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("bulb"),
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::BLACK),
                    store: w::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let (fw, fh) = (frame.size.0 as f32, frame.size.1 as f32);
        pass.set_pipeline(&self.background);
        pass.set_bind_group(0, &self.stage_bg, &[]);
        pass.draw(0..3, 0..1);
        if frame.spill.is_some() {
            pass.set_pipeline(&self.spill);
            pass.set_bind_group(0, &self.spill_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        let o = frame.orb;
        let x0 = o.x.max(0.);
        let y0 = o.y.max(0.);
        if o.w >= 1. && o.x + o.w <= fw + 0.5 && o.y + o.h <= fh + 0.5 {
            pass.set_viewport(o.x, o.y, o.w, o.h, 0., 1.);
            pass.set_scissor_rect(
                x0 as u32,
                y0 as u32,
                (o.w.min(fw - x0)) as u32,
                (o.h.min(fh - y0)) as u32,
            );
            pass.set_pipeline(&self.tide);
            pass.set_bind_group(0, &self.tide_bg, &[]);
            pass.draw(0..DISC_VERTICES, 0..1);
            pass.set_viewport(0., 0., fw, fh, 0., 1.);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
        pass.set_pipeline(&self.vignette);
        pass.set_bind_group(0, &self.vignette_bg, &[]);
        pass.draw(0..3, 0..1);
        let r = frame.wave.rect;
        let reach = 20. * frame.wave.params[0];
        let sx = (r[0] - reach).clamp(0., fw);
        let sy = (r[1] - reach).clamp(0., fh);
        let ex = (r[0] + r[2] + reach).clamp(0., fw);
        let ey = (r[1] + r[3] + reach).clamp(0., fh);
        if ex - sx >= 1. && ey - sy >= 1. {
            pass.set_scissor_rect(sx as u32, sy as u32, (ex - sx) as u32, (ey - sy) as u32);
            pass.set_pipeline(&self.wave);
            pass.set_bind_group(0, &self.wave_bg, &[]);
            pass.draw(0..3, 0..1);
            pass.set_scissor_rect(0, 0, frame.size.0, frame.size.1);
        }
        pass.set_pipeline(&self.panel);
        for (slot, place) in self.panels.iter().zip(frame.panels) {
            if let (Some(p), Some(_)) = (slot, place) {
                pass.set_bind_group(0, &p.bindings, &[]);
                pass.draw(0..4, 0..1);
            }
        }
    }
}
