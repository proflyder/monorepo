use crate::audio::Silent;
use crate::config::Config;
use crate::engine::Engine;
use crate::fetch::{self, Shared};
use crate::host::gpu;
use crate::hud::text::Fonts;
use crate::stage::Viewport;
use crate::time::Local;
use crate::wallpaper::Registry;
use std::path::Path;
use wgpu as w;

pub const WARM_UP_STEPS: u32 = 600;
pub const FORMAT: w::TextureFormat = w::TextureFormat::Rgba8Unorm;

#[derive(Clone, Debug)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub clock: bool,
    pub fetch: bool,
}

#[must_use]
pub fn link(config: &Config, fetch_now: bool) -> Shared {
    let url = fetch::endpoint(config);
    let token = config.token();
    let configured = url.is_some() && !token.is_empty();
    let shared = Shared::new(configured);
    let active = fetch_now && configured && fetch::wanted(config);
    if let Some(url) = active.then(|| fetch::located_endpoint(config)).flatten() {
        shared.record(
            fetch::fetch_once(&fetch::agent(), &url, token),
            fetch::unix_now(),
        );
    }
    shared
}

pub fn render(
    config: Config,
    registry: Registry,
    shared: Shared,
    fonts: Fonts,
    opts: &Options,
) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        opts.width > 0 && opts.height > 0 && opts.width <= 16384 && opts.height <= 16384,
        "bad size"
    );
    let gpu = pollster::block_on(gpu::open(gpu::instance(), None))?;
    render_on(
        &gpu.device,
        &gpu.queue,
        config,
        registry,
        shared,
        fonts,
        opts,
    )
}

pub fn render_on(
    device: &w::Device,
    queue: &w::Queue,
    config: Config,
    registry: Registry,
    shared: Shared,
    fonts: Fonts,
    opts: &Options,
) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        opts.width > 0 && opts.height > 0 && opts.width <= 16384 && opts.height <= 16384,
        "bad size"
    );
    let mut engine = Engine::new(config, registry, Box::new(Silent), shared, fonts);
    engine.show_clock = opts.clock && engine.config.clock.enabled;
    engine.snapshot_stamp = Some(format!("SNAP {}", Local::now().hms()));
    engine.warm_up(WARM_UP_STEPS);
    let slot = engine.attach(device, FORMAT);
    let v = Viewport {
        width: opts.width,
        height: opts.height,
        dpr: opts.scale,
    };
    let now = f64::from(WARM_UP_STEPS) * 0.01;
    engine.panels(slot, device, queue, v, now, true);
    let texture = device.create_texture(&w::TextureDescriptor {
        label: Some("snapshot"),
        size: w::Extent3d {
            width: v.width,
            height: v.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format: FORMAT,
        usage: w::TextureUsages::RENDER_ATTACHMENT
            | w::TextureUsages::COPY_SRC
            | w::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut encoder = device.create_command_encoder(&w::CommandEncoderDescriptor::default());
    engine.encode(slot, queue, &mut encoder, &texture, v, now);
    queue.submit([encoder.finish()]);
    engine.submitted(slot);
    engine.settle(slot, device, queue, v, now);
    let mut encoder = device.create_command_encoder(&w::CommandEncoderDescriptor::default());
    engine.encode(slot, queue, &mut encoder, &texture, v, now);
    queue.submit([encoder.finish()]);
    read_texture(device, queue, &texture, v.width, v.height)
}

pub fn read_texture(
    device: &w::Device,
    queue: &w::Queue,
    texture: &w::Texture,
    width: u32,
    height: u32,
) -> anyhow::Result<Vec<u8>> {
    let row =
        (4 * width).div_ceil(w::COPY_BYTES_PER_ROW_ALIGNMENT) * w::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&w::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row) * u64::from(height),
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&w::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        w::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: w::Origin3d::ZERO,
            aspect: w::TextureAspect::All,
        },
        w::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        w::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(w::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(w::PollType::wait_indefinitely())?;
    rx.recv()??;
    let mapped = slice.get_mapped_range()?;
    let mut rgba = Vec::with_capacity((4 * width * height) as usize);
    for y in 0..height as usize {
        let start = y * row as usize;
        for px in mapped[start..start + 4 * width as usize].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    drop(mapped);
    buffer.unmap();
    Ok(rgba)
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(())
}
