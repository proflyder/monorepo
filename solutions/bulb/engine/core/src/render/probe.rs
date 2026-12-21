use crate::hud::palette::srgb_to_linear;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use wgpu as w;

const SHADER: &str = include_str!("probe.wgsl");

pub const ROWS: u32 = 6;
pub const EVERY: f64 = 0.25;
pub const STEADY_EVERY: f64 = 8.;
pub const PERCENTILE: f32 = 0.98;
const STRIDE: usize = 2;
const PENDING: u8 = 0;
const READY: u8 = 1;
const FAILED: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub slot: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    slot: usize,
    offset: u64,
    width: u32,
}

enum State {
    Idle,
    Copied,
    Mapping(Arc<AtomicU8>),
}

struct Draw {
    device: w::Device,
    pipelines: Vec<(w::TextureFormat, w::RenderPipeline)>,
    table: Vec<u8>,
    rows: Option<w::Buffer>,
    target: Option<(w::TextureView, (u32, u32))>,
}

pub struct Probe {
    draw: Option<Draw>,
    buffer: Option<w::Buffer>,
    rows: Vec<Row>,
    reading: Vec<Row>,
    copies: Vec<(u64, u32, u32, u32)>,
    size: (u32, u32),
    bgra: bool,
    state: State,
    pub at: f64,
    every: f64,
    lut: [f32; 256],
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            draw: None,
            buffer: None,
            rows: Vec::new(),
            reading: Vec::new(),
            copies: Vec::new(),
            size: (0, 0),
            bgra: false,
            state: State::Idle,
            at: f64::NEG_INFINITY,
            every: EVERY,
            lut: std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.)),
        }
    }
}

#[must_use]
pub fn readable(texture: &w::Texture, drawn: bool) -> bool {
    let usage = if drawn {
        w::TextureUsages::STORAGE_BINDING
    } else {
        w::TextureUsages::COPY_SRC
    };
    texture.usage().contains(usage)
        && matches!(
            texture.format(),
            w::TextureFormat::Bgra8Unorm | w::TextureFormat::Rgba8Unorm
        )
}

#[must_use]
pub fn drawn(device: &w::Device) -> bool {
    super::ring::mappable(device) && device.features().contains(STORAGE_READ)
}

pub const STORAGE_READ: w::Features =
    w::Features::BGRA8UNORM_STORAGE.union(w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);

fn pipeline(device: &w::Device, format: w::TextureFormat) -> w::RenderPipeline {
    let name = if format == w::TextureFormat::Bgra8Unorm {
        "bgra8unorm"
    } else {
        "rgba8unorm"
    };
    super::pipeline(
        device,
        w::TextureFormat::R8Unorm,
        &SHADER.replace("FORMAT", name),
        "vs_main",
        "fs_main",
        None,
        w::PrimitiveTopology::TriangleStrip,
    )
}

#[must_use]
pub fn percentile(values: &mut [f32], p: f32) -> f32 {
    if values.is_empty() {
        return 0.;
    }
    let k = ((values.len() - 1) as f32 * p).round() as usize;
    *values.select_nth_unstable_by(k, f32::total_cmp).1
}

impl Probe {
    #[must_use]
    pub fn due(&self, now: f64) -> bool {
        now - self.at >= self.every
    }

    pub fn pace(&mut self, steady: bool) {
        self.every = if steady { STEADY_EVERY } else { EVERY };
    }

    pub fn prepare(&mut self, device: &w::Device, regions: &[Region], size: (u32, u32)) {
        let drawn = drawn(device);
        if drawn && self.draw.is_none() {
            self.draw = Some(Draw {
                device: device.clone(),
                pipelines: Vec::new(),
                table: Vec::new(),
                rows: None,
                target: None,
            });
        }
        let limit = device.limits().max_texture_dimension_2d;
        self.rows.clear();
        self.copies.clear();
        let mut offset = 0u64;
        for r in regions {
            let x = r.x.min(size.0);
            let mut width = r.w.min(size.0 - x);
            if drawn {
                width = width.min(limit);
            }
            if width == 0 || r.h == 0 {
                continue;
            }
            for i in 0..ROWS {
                let y = r.y + (2 * i + 1) * r.h / (2 * ROWS);
                if y >= size.1 {
                    continue;
                }
                self.rows.push(Row {
                    slot: r.slot,
                    offset,
                    width,
                });
                self.copies.push((offset, x, y, width));
                offset += if drawn {
                    u64::from(4 * width)
                } else {
                    u64::from(4 * width).next_multiple_of(256)
                };
            }
        }
        self.size = size;
        if offset > 0 && self.buffer.as_ref().is_none_or(|b| b.size() < offset) {
            if !matches!(self.state, State::Idle) {
                self.copies.clear();
                return;
            }
            let usage = if drawn {
                w::BufferUsages::STORAGE | w::BufferUsages::MAP_READ
            } else {
                w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ
            };
            self.buffer = Some(device.create_buffer(&w::BufferDescriptor {
                label: Some("hud probe"),
                size: offset.next_power_of_two(),
                usage,
                mapped_at_creation: false,
            }));
        }
        if let Some(draw) = self.draw.as_mut() {
            draw.layout(device, &self.copies);
        }
    }

    #[must_use]
    pub fn ready(&self, texture: &w::Texture) -> bool {
        let size = texture.size();
        matches!(self.state, State::Idle)
            && !self.copies.is_empty()
            && readable(texture, self.draw.is_some())
            && (size.width, size.height) == self.size
    }

    pub fn copy(&mut self, encoder: &mut w::CommandEncoder, texture: &w::Texture, now: f64) {
        if !self.ready(texture) {
            return;
        }
        let Some(buffer) = self.buffer.as_ref() else {
            return;
        };
        if let Some(draw) = self.draw.as_mut() {
            if !draw.sample(encoder, texture, buffer) {
                return;
            }
            self.bgra = false;
            self.reading = self.rows.clone();
            self.state = State::Copied;
            self.at = now;
            return;
        }
        for &(offset, x, y, width) in &self.copies {
            encoder.copy_texture_to_buffer(
                w::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: w::Origin3d { x, y, z: 0 },
                    aspect: w::TextureAspect::All,
                },
                w::TexelCopyBufferInfo {
                    buffer,
                    layout: w::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: None,
                        rows_per_image: None,
                    },
                },
                w::Extent3d {
                    width,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.bgra = texture.format() == w::TextureFormat::Bgra8Unorm;
        self.reading = self.rows.clone();
        self.state = State::Copied;
        self.at = now;
    }

    pub fn submitted(&mut self) {
        if !matches!(self.state, State::Copied) {
            return;
        }
        let Some(buffer) = self.buffer.as_ref() else {
            self.state = State::Idle;
            return;
        };
        let flag = Arc::new(AtomicU8::new(PENDING));
        let done = flag.clone();
        buffer.slice(..).map_async(w::MapMode::Read, move |r| {
            done.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release);
        });
        self.state = State::Mapping(flag);
    }

    pub fn take(&mut self, device: &w::Device, wait: bool) -> Option<Vec<(usize, f32)>> {
        let State::Mapping(flag) = &self.state else {
            return None;
        };
        let poll = if wait {
            w::PollType::wait_indefinitely()
        } else {
            w::PollType::Poll
        };
        let _ = device.poll(poll);
        match flag.load(Ordering::Acquire) {
            PENDING => return None,
            FAILED => {
                self.state = State::Idle;
                return None;
            }
            _ => {}
        }
        self.state = State::Idle;
        let buffer = self.buffer.as_ref()?;
        let out = {
            let mapped = buffer.slice(..).get_mapped_range().ok()?;
            self.reduce(&mapped)
        };
        buffer.unmap();
        Some(out)
    }

    fn reduce(&self, bytes: &[u8]) -> Vec<(usize, f32)> {
        let (r, b) = if self.bgra { (2, 0) } else { (0, 2) };
        let mut slots: BTreeMap<usize, Vec<f32>> = BTreeMap::new();
        for row in &self.reading {
            let start = row.offset as usize;
            let end = start + 4 * row.width as usize;
            let Some(px) = bytes.get(start..end) else {
                continue;
            };
            let values = slots.entry(row.slot).or_default();
            for p in px.as_chunks::<4>().0.iter().step_by(STRIDE) {
                let lin = |c: u8| self.lut[usize::from(c)];
                values.push(0.2126 * lin(p[r]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[b]));
            }
        }
        slots
            .into_iter()
            .map(|(slot, mut v)| (slot, percentile(&mut v, PERCENTILE)))
            .collect()
    }
}

impl Draw {
    fn layout(&mut self, device: &w::Device, copies: &[(u64, u32, u32, u32)]) {
        let table: Vec<u8> = copies
            .iter()
            .flat_map(|&(offset, x, y, width)| {
                [x, y, width, (offset / 4) as u32]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
            })
            .collect();
        if table.is_empty() || (table == self.table && self.rows.is_some()) {
            return;
        }
        let rows = device.create_buffer(&w::BufferDescriptor {
            label: Some("hud probe rows"),
            size: table.len() as u64,
            usage: w::BufferUsages::STORAGE,
            mapped_at_creation: true,
        });
        if let Ok(mut range) = rows.slice(..).get_mapped_range_mut() {
            range.copy_from_slice(&table);
        }
        rows.unmap();
        self.rows = Some(rows);
        self.table = table;
        let extent = (
            copies.iter().map(|c| c.3).max().unwrap_or(1),
            copies.len() as u32,
        );
        if self.target.as_ref().is_none_or(|t| t.1 != extent) {
            let texture = device.create_texture(&w::TextureDescriptor {
                label: Some("hud probe"),
                size: w::Extent3d {
                    width: extent.0,
                    height: extent.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: w::TextureFormat::R8Unorm,
                usage: w::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&w::TextureViewDescriptor::default());
            self.target = Some((view, extent));
        }
    }

    fn pipeline(&mut self, format: w::TextureFormat) -> &w::RenderPipeline {
        let i = if let Some(i) = self.pipelines.iter().position(|(f, _)| *f == format) {
            i
        } else {
            self.pipelines
                .push((format, pipeline(&self.device, format)));
            self.pipelines.len() - 1
        };
        &self.pipelines[i].1
    }

    fn sample(
        &mut self,
        encoder: &mut w::CommandEncoder,
        texture: &w::Texture,
        buffer: &w::Buffer,
    ) -> bool {
        let pipeline = self.pipeline(texture.format()).clone();
        let (Some(rows), Some((target, _))) = (self.rows.as_ref(), self.target.as_ref()) else {
            return false;
        };
        let source = texture.create_view(&w::TextureViewDescriptor::default());
        let bind = self.device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("hud probe"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(&source),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: rows.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("hud probe"),
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::BLACK),
                    store: w::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..4, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_ignores_thin_bright_streaks() {
        let mut v: Vec<f32> = (0..100).map(|i| if i < 5 { 0.9 } else { 0.02 }).collect();
        assert!((percentile(&mut v, 0.9) - 0.02).abs() < 1e-6);
        let mut glow: Vec<f32> = (0..100).map(|i| if i < 40 { 0.3 } else { 0.02 }).collect();
        assert!((percentile(&mut glow, PERCENTILE) - 0.3).abs() < 1e-6);
        assert!(percentile(&mut [], PERCENTILE).abs() < 1e-6);
    }

    #[test]
    fn steady_background_slows_the_probe() {
        let mut p = Probe::default();
        assert!(p.due(0.));
        p.at = 0.;
        assert!(p.due(EVERY));
        p.pace(true);
        assert!(!p.due(EVERY));
        assert!(!p.due(STEADY_EVERY - 0.01));
        assert!(p.due(STEADY_EVERY));
        p.pace(false);
        assert!(p.due(EVERY));
    }
}
