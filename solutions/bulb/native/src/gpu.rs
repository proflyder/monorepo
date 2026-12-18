use super::Result;
use std::sync::Arc;
use wgpu as w;

const BULB_RADIUS: f32 = 0.68;
use winit::{dpi::PhysicalSize, window::Window};

pub struct Renderer {
    surface: w::Surface<'static>,
    config: w::SurfaceConfiguration,
    device: w::Device,
    queue: w::Queue,
    pipeline: w::RenderPipeline,
    uniform: w::Buffer,
    bindings: w::BindGroup,
    spill: w::RenderPipeline,
    spill_uniform: w::Buffer,
    spill_bindings: w::BindGroup,
    resample: w::RenderPipeline,
    target: Option<(w::TextureView, w::BindGroup)>,
    scale: u32,
}
pub(crate) fn pipeline(
    device: &w::Device,
    format: w::TextureFormat,
    source: &str,
) -> w::RenderPipeline {
    let shader = device.create_shader_module(w::ShaderModuleDescriptor {
        label: None,
        source: w::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: w::VertexState {
            module: &shader,
            entry_point: Some(if source.contains("fn vs_disc(") {
                "vs_disc"
            } else {
                "vs_main"
            }),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(w::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(w::ColorTargetState {
                format,
                blend: Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}
impl Renderer {
    pub async fn new(window: Arc<Window>) -> Result<Self> {
        let instance = w::Instance::default();
        let surface = instance.create_surface(window)?;
        let adapter = instance
            .request_adapter(&w::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .ok_or("No compatible GPU")?;
        let info = adapter.get_info();
        eprintln!("{} ({:?})", info.name, info.backend);
        let (device, queue) = adapter
            .request_device(
                &w::DeviceDescriptor {
                    required_features: adapter.features() & w::Features::TIMESTAMP_QUERY,
                    required_limits: w::Limits::default().using_resolution(adapter.limits()),
                    ..Default::default()
                },
                None,
            )
            .await?;
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("No display mode")?;
        config.format = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(|f| {
                matches!(
                    f,
                    w::TextureFormat::Bgra8Unorm | w::TextureFormat::Rgba8Unorm
                )
            })
            .ok_or("No 8-bit UNORM display format")?;
        config.present_mode = w::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 1;
        let uniform = device.create_buffer(&w::BufferDescriptor {
            label: Some("Scene"),
            size: 256,
            mapped_at_creation: false,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let material = pipeline(
            &device,
            config.format,
            include_str!("../../shaders/tide.wgsl"),
        );
        let resample = pipeline(&device, config.format, include_str!("resample.wgsl"));
        let spill = pipeline(
            &device,
            config.format,
            include_str!("../../shaders/spill.wgsl"),
        );
        let spill_uniform = device.create_buffer(&w::BufferDescriptor {
            label: Some("Spill"),
            size: 256,
            mapped_at_creation: false,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let spill_bindings = device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &spill.get_bind_group_layout(0),
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: spill_uniform.as_entire_binding(),
            }],
        });
        let bindings = device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &material.get_bind_group_layout(0),
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Ok(Self {
            device,
            queue,
            surface,
            config,
            pipeline: material,
            resample,
            uniform,
            bindings,
            spill,
            spill_uniform,
            spill_bindings,
            target: None,
            scale: 100,
        })
    }
    pub fn scale(&self) -> u32 {
        self.scale
    }
    pub fn resize(&mut self, size: PhysicalSize<u32>, scale: u32) -> Result<()> {
        let width = (size.width * scale + 50) / 100;
        let height = (size.height * scale + 50) / 100;
        let limit = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width.max(height).max(size.width).max(size.height) > limit {
            return Err(
                format!("Unsupported output {size:?} / render grid {width}x{height}").into(),
            );
        }
        let target = if scale == 100 {
            None
        } else {
            self.device.push_error_scope(w::ErrorFilter::OutOfMemory);
            let texture = self.device.create_texture(&w::TextureDescriptor {
                size: w::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: self.config.format,
                usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING,
                label: Some("Scaled scene"),
                view_formats: &[self.config.format.add_srgb_suffix()],
            });
            if let Some(err) = pollster::block_on(self.device.pop_error_scope()) {
                return Err(err.into());
            }
            let target = texture.create_view(&Default::default());
            let linear = texture.create_view(&w::TextureViewDescriptor {
                format: Some(self.config.format.add_srgb_suffix()),
                ..Default::default()
            });
            let sampler = self.device.create_sampler(&w::SamplerDescriptor {
                mag_filter: w::FilterMode::Linear,
                min_filter: w::FilterMode::Linear,
                ..Default::default()
            });
            let bindings = self.device.create_bind_group(&w::BindGroupDescriptor {
                label: None,
                layout: &self.resample.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: w::BindingResource::TextureView(&linear),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            Some((target, bindings))
        };
        if size.width != self.config.width
            || size.height != self.config.height
            || self.scale == scale
        {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
        }
        self.scale = scale;
        self.target = target;
        Ok(())
    }
    pub fn render(&mut self, values: &[f32; 64]) -> Result<()> {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(w::SurfaceError::Timeout) => return Ok(()),
            Err(w::SurfaceError::Lost | w::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let output = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw_scene(values, &output, &mut encoder, None);
        self.queue.submit([encoder.finish()]);
        frame.present();
        Ok(())
    }

    fn draw_scene(
        &self,
        values: &[f32; 64],
        output: &w::TextureView,
        encoder: &mut w::CommandEncoder,
        clocks: Option<(&w::QuerySet, u32, PhysicalSize<u32>)>,
    ) {
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(values));
        let aspect = values[0];
        let reflections = values[46] > 0.;
        let place = [0., 0., BULB_RADIUS * aspect.min(1.), aspect];
        self.queue.write_buffer(
            &self.spill_uniform,
            0,
            bytemuck::cast_slice(&bulb::spill(values, place)),
        );
        let mut draw =
            |view: &w::TextureView, pipeline: &w::RenderPipeline, group: &w::BindGroup| {
                let mut p = encoder.begin_render_pass(&w::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(w::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        ops: w::Operations {
                            load: w::LoadOp::Clear(w::Color {
                                r: 0.012,
                                g: 0.016,
                                b: 0.062,
                                a: 1.,
                            }),
                            store: w::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: clocks.map(|(query_set, index, _)| {
                        w::RenderPassTimestampWrites {
                            query_set,
                            beginning_of_pass_write_index: Some(index),
                            end_of_pass_write_index: Some(index + 1),
                        }
                    }),
                    occlusion_query_set: None,
                });
                if reflections && std::ptr::eq(pipeline, &self.pipeline) {
                    p.set_pipeline(&self.spill);
                    p.set_bind_group(0, &self.spill_bindings, &[]);
                    p.draw(0..3, 0..1);
                }
                p.set_pipeline(pipeline);
                if std::ptr::eq(pipeline, &self.pipeline) {
                    let size = clocks.map(|(_, _, size)| size).unwrap_or_else(|| {
                        PhysicalSize::new(
                            (self.config.width * self.scale + 50) / 100,
                            (self.config.height * self.scale + 50) / 100,
                        )
                    });
                    let side = size.width.min(size.height);
                    p.set_scissor_rect(
                        (size.width - side) / 2,
                        (size.height - side) / 2,
                        side,
                        side,
                    );
                }
                p.set_bind_group(0, group, &[]);
                p.draw(
                    0..if std::ptr::eq(pipeline, &self.pipeline) {
                        72
                    } else {
                        3
                    },
                    0..1,
                )
            };
        if let Some((view, group)) = &self.target {
            draw(view, &self.pipeline, &self.bindings);
            draw(output, &self.resample, group);
        } else {
            draw(output, &self.pipeline, &self.bindings)
        }
    }

    pub fn probe(&self, values: &[f32; 64]) -> Result<u64> {
        let size = w::Extent3d {
            width: self.config.width,
            height: self.config.height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&w::TextureDescriptor {
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: self.config.format,
            usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
            label: None,
            view_formats: &[],
        });
        let row = (size.width * 4).div_ceil(256) * 256;
        let read = self.device.create_buffer(&w::BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(size.height),
            mapped_at_creation: false,
            usage: w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw_scene(
            values,
            &texture.create_view(&Default::default()),
            &mut encoder,
            None,
        );
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &read,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        read.slice(..).map_async(w::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(w::Maintain::Wait);
        rx.recv()??;
        let bytes = read.slice(..).get_mapped_range();
        let mut sum = 0u64;
        let mut visible = 0u64;
        for line in bytes.chunks_exact(row as usize) {
            for p in line[..size.width as usize * 4].as_chunks::<4>().0 {
                let rgb = p[0] as u64 + p[1] as u64 + p[2] as u64;
                sum += rgb;
                if rgb > 50 {
                    visible += 1
                }
            }
        }
        if visible < 1000 || visible > u64::from(size.width) * u64::from(size.height) / 2 {
            return Err("Expected a visible form and an uncovered background".into());
        }
        println!("{}%: {visible} lit pixels, RGB sum {sum}", self.scale);
        Ok(sum)
    }
}

#[path = "bench.rs"]
mod bench;
