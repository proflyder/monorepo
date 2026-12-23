pub mod manifest;

use super::shader::{ENTRY, ShaderUniform, shader_uniform};
use super::{DEFAULT_ACCENT, FrameContext, Signal, Slots, Wallpaper};
use crate::config::Config;
use crate::feed::CONTROLS;
use crate::render::ring::Uniform;
use crate::render::{pipeline_with, uniform};
use crate::stage::Viewport;
use manifest::{FIRST_INPUT_BINDING, Format, Image, Input, Package};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use wgpu as w;
use wgpu::util::DeviceExt;

pub const RELOAD_EVERY_STEPS: u32 = 100;
pub const PACKAGES_DIR: &str = "wallpapers";
const FINGERPRINT_LIMIT: usize = 512;

#[must_use]
pub fn packages_dir(config: &Config) -> Option<PathBuf> {
    config
        .wallpaper
        .dir
        .clone()
        .or_else(|| crate::config::app_dir().map(|d| d.join(PACKAGES_DIR)))
}

type Fingerprint = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn fingerprint(dir: &Path) -> Fingerprint {
    let mut out = Vec::new();
    let mut pending = vec![(dir.to_path_buf(), 0)];
    while let Some((at, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= FINGERPRINT_LIMIT {
                break;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if depth < 2 {
                    pending.push((entry.path(), depth + 1));
                }
            } else {
                out.push((entry.path(), meta.len(), meta.modified().ok()));
            }
        }
    }
    out.sort();
    out
}

const fn texture_format(format: Format) -> w::TextureFormat {
    match format {
        Format::Rgba16float => w::TextureFormat::Rgba16Float,
        Format::Rgba8unorm => w::TextureFormat::Rgba8Unorm,
    }
}

struct Target {
    views: Vec<w::TextureView>,
}

struct Pass {
    pipeline: w::RenderPipeline,
    layout: w::BindGroupLayout,
}

struct Sized {
    size: (u32, u32),
    targets: Vec<Target>,
    canvases: Vec<w::Buffer>,
    groups: Vec<Vec<[w::BindGroup; 2]>>,
}

struct View {
    device: w::Device,
    format: w::TextureFormat,
    package: Arc<Package>,
    wallpaper: Uniform,
    params: w::Buffer,
    params_data: Vec<u8>,
    clamp: w::Sampler,
    repeat: w::Sampler,
    textures: Vec<(w::Texture, w::TextureView, Image)>,
    uploaded: bool,
    passes: Vec<Pass>,
    sized: Option<Sized>,
    frame: u64,
}

fn sampler(device: &w::Device, mode: w::AddressMode, label: &str) -> w::Sampler {
    device.create_sampler(&w::SamplerDescriptor {
        label: Some(label),
        address_mode_u: mode,
        address_mode_v: mode,
        address_mode_w: mode,
        mag_filter: w::FilterMode::Linear,
        min_filter: w::FilterMode::Linear,
        ..w::SamplerDescriptor::default()
    })
}

fn layout_entries(inputs: usize) -> Vec<w::BindGroupLayoutEntry> {
    let buffer = |binding| w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::VERTEX_FRAGMENT,
        ty: w::BindingType::Buffer {
            ty: w::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let sampler = |binding| w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::FRAGMENT,
        ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
        count: None,
    };
    let mut entries = vec![buffer(0), buffer(1), buffer(2), sampler(3), sampler(4)];
    for i in 0..inputs {
        entries.push(w::BindGroupLayoutEntry {
            binding: FIRST_INPUT_BINDING + i as u32,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        });
    }
    entries
}

fn params_bytes(package: &Package) -> Vec<u8> {
    let mut data: Vec<f32> = package.params.iter().flat_map(|(_, v)| *v).collect();
    if data.is_empty() {
        data.resize(4, 0.);
    }
    bytemuck::cast_slice(&data).to_vec()
}

fn create_texture(device: &w::Device, image: &Image) -> (w::Texture, w::TextureView) {
    let texture = device.create_texture(&w::TextureDescriptor {
        label: Some("package texture"),
        size: w::Extent3d {
            width: image.width,
            height: image.height,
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
    let view = texture.create_view(&w::TextureViewDescriptor::default());
    (texture, view)
}

fn build_view(
    device: &w::Device,
    format: w::TextureFormat,
    package: &Arc<Package>,
) -> anyhow::Result<View> {
    let scope = device.push_error_scope(w::ErrorFilter::Validation);
    let mut passes = Vec::new();
    let last = package.passes.len() - 1;
    for (i, pass) in package.passes.iter().enumerate() {
        let layout = device.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("package pass"),
            entries: &layout_entries(pass.inputs.len()),
        });
        let pipeline_layout = device.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("package pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let target_format = pass
            .target
            .map_or(format, |t| texture_format(package.targets[t].format));
        debug_assert!(i == last || pass.target.is_some());
        let pipeline = pipeline_with(
            device,
            target_format,
            &pass.source,
            ("wallpaper_vs", ENTRY),
            None,
            w::PrimitiveTopology::TriangleList,
            Some(&pipeline_layout),
        );
        passes.push(Pass { pipeline, layout });
    }
    let textures = package
        .textures
        .iter()
        .map(|image| {
            let (texture, view) = create_texture(device, image);
            (texture, view, image.clone())
        })
        .collect();
    let params_data = params_bytes(package);
    let view = View {
        device: device.clone(),
        format,
        package: package.clone(),
        wallpaper: Uniform::new(device, size_of::<ShaderUniform>() as u64, "package"),
        params: uniform(device, params_data.len() as u64, "package params"),
        params_data,
        clamp: sampler(device, w::AddressMode::ClampToEdge, "package clamp"),
        repeat: sampler(device, w::AddressMode::Repeat, "package repeat"),
        textures,
        uploaded: false,
        passes,
        sized: None,
        frame: 0,
    };
    if let Some(e) = pollster::block_on(scope.pop()) {
        anyhow::bail!("{e}");
    }
    Ok(view)
}

fn scaled(size: (u32, u32), scale: f32) -> (u32, u32) {
    let s = |v: u32| ((v as f32 * scale).round() as u32).clamp(1, 16384);
    (s(size.0), s(size.1))
}

fn build_sized(view: &View, size: (u32, u32)) -> anyhow::Result<Sized> {
    let (device, package) = (&view.device, &*view.package);
    let scope = device.push_error_scope(w::ErrorFilter::Validation);
    let targets: Vec<Target> = package
        .targets
        .iter()
        .map(|spec| {
            let (width, height) = scaled(size, spec.scale);
            let count = if spec.feedback { 2 } else { 1 };
            let views = (0..count)
                .map(|_| {
                    device
                        .create_texture(&w::TextureDescriptor {
                            label: Some("package target"),
                            size: w::Extent3d {
                                width,
                                height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: w::TextureDimension::D2,
                            format: texture_format(spec.format),
                            usage: w::TextureUsages::TEXTURE_BINDING
                                | w::TextureUsages::RENDER_ATTACHMENT,
                            view_formats: &[],
                            texture_binding_view_dimension: None,
                        })
                        .create_view(&w::TextureViewDescriptor::default())
                })
                .collect();
            Target { views }
        })
        .collect();
    let mut canvases = Vec::new();
    let mut groups = Vec::new();
    for (pass, gpu) in package.passes.iter().zip(&view.passes) {
        let (width, height) = pass
            .target
            .map_or(size, |t| scaled(size, package.targets[t].scale));
        let canvas_data = [
            width as f32,
            height as f32,
            1. / width as f32,
            1. / height as f32,
        ];
        let canvas = device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("package canvas"),
            contents: bytemuck::cast_slice(&canvas_data),
            usage: w::BufferUsages::UNIFORM,
        });
        let group = |buffer: &w::Buffer, parity: usize| {
            let mut entries = vec![
                w::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: view.params.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: canvas.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::Sampler(&view.clamp),
                },
                w::BindGroupEntry {
                    binding: 4,
                    resource: w::BindingResource::Sampler(&view.repeat),
                },
            ];
            for (i, input) in pass.inputs.iter().enumerate() {
                let texture = match *input {
                    Input::Texture(t) => &view.textures[t].1,
                    Input::Target(t) => write_view(&targets[t], parity),
                    Input::Previous(t) => read_view(&targets[t], parity),
                };
                entries.push(w::BindGroupEntry {
                    binding: FIRST_INPUT_BINDING + i as u32,
                    resource: w::BindingResource::TextureView(texture),
                });
            }
            device.create_bind_group(&w::BindGroupDescriptor {
                label: Some("package pass"),
                layout: &gpu.layout,
                entries: &entries,
            })
        };
        groups.push(view.wallpaper.bind(|b| [group(b, 0), group(b, 1)]));
        canvases.push(canvas);
    }
    if let Some(e) = pollster::block_on(scope.pop()) {
        anyhow::bail!("{e}");
    }
    Ok(Sized {
        size,
        targets,
        canvases,
        groups,
    })
}

fn write_view(target: &Target, parity: usize) -> &w::TextureView {
    &target.views[parity % target.views.len()]
}

fn read_view(target: &Target, parity: usize) -> &w::TextureView {
    &target.views[(parity + 1) % target.views.len()]
}

pub struct PackageWallpaper {
    selector: String,
    package: Arc<Package>,
    generation: u64,
    stamp: Fingerprint,
    steps: u32,
    views: Slots<View>,
}

impl PackageWallpaper {
    pub fn open(selector: &str, config: &Config) -> anyhow::Result<Self> {
        let dir = manifest::locate(selector, packages_dir(config).as_deref())?;
        Self::load(selector, &dir)
    }

    pub fn load(selector: &str, dir: &Path) -> anyhow::Result<Self> {
        let stamp = fingerprint(dir);
        let package = manifest::load(dir)?;
        crate::logfile::say(&format!(
            "wallpaper package {:?} from {}: {} pass(es)",
            package.title,
            dir.display(),
            package.passes.len()
        ));
        Ok(Self {
            selector: selector.to_owned(),
            package: Arc::new(package),
            generation: 0,
            stamp,
            steps: 0,
            views: Slots::default(),
        })
    }

    #[must_use]
    pub fn package(&self) -> &Package {
        &self.package
    }

    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn reload_if_changed(&mut self) -> bool {
        let stamp = fingerprint(&self.package.dir);
        if stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        match manifest::load(&self.package.dir) {
            Ok(package) => {
                crate::logfile::say(&format!("wallpaper package {:?} reloaded", package.title));
                self.package = Arc::new(package);
                self.generation += 1;
                true
            }
            Err(e) => {
                crate::logfile::error(&format!(
                    "wallpaper package {}: {e:#}, keeping the previous version",
                    self.package.dir.display()
                ));
                false
            }
        }
    }

    fn refresh(&mut self, slot: usize, size: (u32, u32)) {
        let Some(view) = self.views.get_mut(slot) else {
            return;
        };
        if Arc::ptr_eq(&view.package, &self.package) {
            return;
        }
        let fresh = build_view(&view.device, view.format, &self.package).and_then(|mut fresh| {
            fresh.sized = Some(build_sized(&fresh, size)?);
            Ok(fresh)
        });
        match fresh {
            Ok(fresh) => *view = fresh,
            Err(e) => {
                crate::logfile::error(&format!(
                    "wallpaper package {}: {e:#}, keeping the previous version",
                    self.package.dir.display()
                ));
                self.package = view.package.clone();
            }
        }
    }
}

impl Wallpaper for PackageWallpaper {
    fn name(&self) -> &str {
        &self.selector
    }

    fn step(&mut self, _controls: Option<[f32; CONTROLS]>, _signal: &Signal) {
        self.steps = self.steps.wrapping_add(1);
        if self.steps.is_multiple_of(RELOAD_EVERY_STEPS) {
            self.reload_if_changed();
        }
    }

    fn accent(&self) -> [f32; 3] {
        self.package.accent.unwrap_or(DEFAULT_ACCENT)
    }

    fn attach(&mut self, device: &w::Device, format: w::TextureFormat) -> anyhow::Result<usize> {
        let view = build_view(device, format, &self.package)?;
        Ok(self.views.insert(view))
    }

    fn detach(&mut self, slot: usize) {
        self.views.remove(slot);
    }

    fn resize(&mut self, slot: usize, viewport: Viewport) {
        if let Some(view) = self.views.get_mut(slot)
            && view
                .sized
                .as_ref()
                .is_some_and(|s| s.size != (viewport.width, viewport.height))
        {
            view.sized = None;
        }
    }

    fn encode(
        &mut self,
        slot: usize,
        queue: &w::Queue,
        encoder: &mut w::CommandEncoder,
        frame: &FrameContext,
    ) {
        let size = (frame.viewport.width.max(1), frame.viewport.height.max(1));
        self.refresh(slot, size);
        let accent = self.accent();
        let Some(view) = self.views.get_mut(slot) else {
            return;
        };
        let package = view.package.clone();
        if view.sized.as_ref().is_none_or(|s| s.size != size) {
            match build_sized(view, size) {
                Ok(sized) => view.sized = Some(sized),
                Err(e) => {
                    crate::logfile::error(&format!(
                        "wallpaper package {}: {e:#}",
                        package.dir.display()
                    ));
                    view.sized = None;
                    return;
                }
            }
        }
        if !view.uploaded {
            for (texture, _, image) in &view.textures {
                queue.write_texture(
                    texture.as_image_copy(),
                    &image.rgba,
                    w::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * image.width),
                        rows_per_image: Some(image.height),
                    },
                    w::Extent3d {
                        width: image.width,
                        height: image.height,
                        depth_or_array_layers: 1,
                    },
                );
            }
            queue.write_buffer(&view.params, 0, &view.params_data);
            view.uploaded = true;
        }
        let u = shader_uniform(frame, accent);
        let ring = view.wallpaper.write(queue, bytemuck::bytes_of(&u));
        let Some(sized) = view.sized.as_ref() else {
            return;
        };
        let parity = (view.frame % 2) as usize;
        for (i, pass) in package.passes.iter().enumerate() {
            let Some(t) = pass.target else {
                continue;
            };
            let mut rp = encoder.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("package pass"),
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: write_view(&sized.targets[t], parity),
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                        store: w::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&view.passes[i].pipeline);
            rp.set_bind_group(0, &sized.groups[i][ring][parity], &[]);
            rp.draw(0..3, 0..1);
        }
        debug_assert_eq!(sized.canvases.len(), package.passes.len());
    }

    fn render(
        &mut self,
        slot: usize,
        _queue: &w::Queue,
        pass: &mut w::RenderPass<'_>,
        _frame: &FrameContext,
    ) {
        let Some(view) = self.views.get_mut(slot) else {
            return;
        };
        let Some(sized) = view.sized.as_ref() else {
            return;
        };
        let parity = (view.frame % 2) as usize;
        let last = view.passes.len() - 1;
        pass.set_pipeline(&view.passes[last].pipeline);
        let ring = view.wallpaper.current();
        pass.set_bind_group(0, &sized.groups[last][ring][parity], &[]);
        pass.draw(0..3, 0..1);
        view.frame += 1;
    }

    fn submitted(&mut self, slot: usize) {
        if let Some(view) = self.views.get(slot) {
            view.wallpaper.submitted();
        }
    }
}
