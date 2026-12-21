use crate::hud::paint::Panel;
use crate::stage::PanelUniform;
use wgpu as w;

pub mod probe;
pub mod ring;

pub const PANEL: &str = include_str!("panel.wgsl");
pub const PANELS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    pub pulse: f32,
}

#[must_use]
pub fn pipeline(
    device: &w::Device,
    format: w::TextureFormat,
    source: &str,
    vs: &str,
    fs: &str,
    blend: Option<w::BlendState>,
    topology: w::PrimitiveTopology,
) -> w::RenderPipeline {
    pipeline_with(device, format, source, (vs, fs), blend, topology, None)
}

#[must_use]
pub fn pipeline_with(
    device: &w::Device,
    format: w::TextureFormat,
    source: &str,
    (vs, fs): (&str, &str),
    blend: Option<w::BlendState>,
    topology: w::PrimitiveTopology,
    layout: Option<&w::PipelineLayout>,
) -> w::RenderPipeline {
    let module = device.create_shader_module(w::ShaderModuleDescriptor {
        label: Some(fs),
        source: w::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fs),
        layout,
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

#[must_use]
pub fn uniform(device: &w::Device, size: u64, label: &str) -> w::Buffer {
    device.create_buffer(&w::BufferDescriptor {
        label: Some(label),
        size,
        usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[must_use]
pub fn bind(device: &w::Device, p: &w::RenderPipeline, buf: &w::Buffer) -> w::BindGroup {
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
pub fn surface_usage(caps: &w::SurfaceCapabilities, device: &w::Device) -> w::TextureUsages {
    let read = if probe::drawn(device) {
        w::TextureUsages::STORAGE_BINDING
    } else {
        w::TextureUsages::COPY_SRC
    };
    w::TextureUsages::RENDER_ATTACHMENT | (caps.usages & read)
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

pub fn begin_pass<'e>(
    encoder: &'e mut w::CommandEncoder,
    view: &w::TextureView,
) -> w::RenderPass<'e> {
    pass(encoder, view, w::LoadOp::Clear(w::Color::BLACK))
}

pub fn resume_pass<'e>(
    encoder: &'e mut w::CommandEncoder,
    view: &w::TextureView,
) -> w::RenderPass<'e> {
    pass(encoder, view, w::LoadOp::Load)
}

fn pass<'e>(
    encoder: &'e mut w::CommandEncoder,
    view: &w::TextureView,
    load: w::LoadOp<w::Color>,
) -> w::RenderPass<'e> {
    encoder.begin_render_pass(&w::RenderPassDescriptor {
        label: Some("wallpaper"),
        color_attachments: &[Some(w::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: w::Operations {
                load,
                store: w::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

struct PanelGpu {
    uniform: ring::Uniform,
    bindings: Vec<w::BindGroup>,
    size: (u32, u32),
    _base: w::Texture,
    _pulse: w::Texture,
    origin: (f32, f32),
    period: Option<f32>,
}

pub struct PanelLayer {
    panel: w::RenderPipeline,
    sampler: w::Sampler,
    panels: [Option<PanelGpu>; PANELS],
}

impl PanelLayer {
    #[must_use]
    pub fn new(device: &w::Device, format: w::TextureFormat) -> Self {
        let panel = pipeline(
            device,
            format,
            PANEL,
            "vs_main",
            "fs_main",
            Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            w::PrimitiveTopology::TriangleStrip,
        );
        let sampler = device.create_sampler(&w::SamplerDescriptor {
            label: Some("panel"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..w::SamplerDescriptor::default()
        });
        Self {
            panel,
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
        let uniform = ring::Uniform::new(device, size_of::<PanelUniform>() as u64, "panel");
        let layout = self.panel.get_bind_group_layout(0);
        let base_view = base.create_view(&w::TextureViewDescriptor::default());
        let pulse_view = pulse.create_view(&w::TextureViewDescriptor::default());
        let bindings = uniform.bind(|buffer| {
            device.create_bind_group(&w::BindGroupDescriptor {
                label: Some("panel"),
                layout: &layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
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
            })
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

    pub fn submitted(&self) {
        for p in self.panels.iter().flatten() {
            p.uniform.submitted();
        }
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
        &mut self,
        queue: &w::Queue,
        pass: &mut w::RenderPass<'_>,
        size: (u32, u32),
        places: [Option<Place>; PANELS],
    ) {
        for (slot, place) in self.panels.iter_mut().zip(places) {
            if let (Some(p), Some(place)) = (slot, place) {
                let u = PanelUniform {
                    rect: [place.x, place.y, p.size.0 as f32, p.size.1 as f32],
                    size: [size.0 as f32, size.1 as f32],
                    opacity: place.opacity,
                    pulse: if p.period.is_some() { place.pulse } else { 0. },
                };
                p.uniform.write(queue, bytemuck::bytes_of(&u));
            }
        }
        pass.set_pipeline(&self.panel);
        for (slot, place) in self.panels.iter().zip(places) {
            if let (Some(p), Some(_)) = (slot, place) {
                pass.set_bind_group(0, &p.bindings[p.uniform.current()], &[]);
                pass.draw(0..4, 0..1);
            }
        }
    }
}
