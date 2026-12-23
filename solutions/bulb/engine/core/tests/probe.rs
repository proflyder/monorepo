use wallpaper_engine::render::probe::{Probe, Region};
use wgpu as w;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 32;

fn gpu() -> Option<wallpaper_engine::host::gpu::Gpu> {
    pollster::block_on(wallpaper_engine::host::gpu::open(
        wallpaper_engine::host::gpu::instance(),
        None,
    ))
    .inspect_err(|e| {
        let required = std::env::var_os("BULB_REQUIRE_GPU").is_some();
        assert!(!required, "BULB_REQUIRE_GPU is set: {e:#}");
        eprintln!("skipped: no GPU adapter");
    })
    .ok()
}

fn frame(gpu: &wallpaper_engine::host::gpu::Gpu, format: w::TextureFormat) -> w::Texture {
    let texture = gpu.device.create_texture(&w::TextureDescriptor {
        label: None,
        size: w::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: w::TextureUsages::STORAGE_BINDING
            | w::TextureUsages::COPY_SRC
            | w::TextureUsages::COPY_DST
            | w::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let red = if format == w::TextureFormat::Bgra8Unorm {
        [0, 0, 255, 255]
    } else {
        [255, 0, 0, 255]
    };
    let mut data = Vec::new();
    for _ in 0..HEIGHT {
        for x in 0..WIDTH {
            data.extend_from_slice(if x < WIDTH / 2 { &red } else { &[0, 0, 0, 255] });
        }
    }
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &data,
        w::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * WIDTH),
            rows_per_image: Some(HEIGHT),
        },
        texture.size(),
    );
    texture
}

fn luminance(
    gpu: &wallpaper_engine::host::gpu::Gpu,
    format: w::TextureFormat,
) -> Vec<(usize, f32)> {
    let texture = frame(gpu, format);
    let mut probe = Probe::default();
    let regions = [
        Region {
            slot: 0,
            x: 2,
            y: 4,
            w: 20,
            h: 20,
        },
        Region {
            slot: 1,
            x: 40,
            y: 0,
            w: 30,
            h: 32,
        },
    ];
    probe.prepare(&gpu.device, &regions, (WIDTH, HEIGHT));
    assert!(probe.ready(&texture));
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    probe.copy(&mut encoder, &texture, 0.);
    gpu.queue.submit([encoder.finish()]);
    probe.submitted();
    probe.take(&gpu.device, true).expect("probe result")
}

#[test]
fn probe_reads_the_frame_under_each_region() {
    let Some(gpu) = gpu() else {
        return;
    };
    let scope = gpu.device.push_error_scope(w::ErrorFilter::Validation);
    for format in [w::TextureFormat::Bgra8Unorm, w::TextureFormat::Rgba8Unorm] {
        let got = luminance(&gpu, format);
        assert_eq!(got.len(), 2, "{format:?}: {got:?}");
        assert_eq!(got[0].0, 0);
        assert!((got[0].1 - 0.2126).abs() < 1e-3, "{format:?}: {got:?}");
        assert_eq!(got[1].0, 1);
        assert!(got[1].1.abs() < 1e-3, "{format:?}: {got:?}");
    }
    assert!(pollster::block_on(scope.pop()).is_none());
}
