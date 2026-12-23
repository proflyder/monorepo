use wallpaper_engine::render::ring::{self, Uniform};
use wgpu as w;

const SHADER: &str = "
@group(0) @binding(0) var<uniform> color: vec4<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2. - 1., 0., 1.);
}
@fragment fn fs() -> @location(0) vec4<f32> { return color; }
";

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

fn read(gpu: &wallpaper_engine::host::gpu::Gpu, texture: &w::Texture) -> [u8; 4] {
    let buffer = gpu.device.create_buffer(&w::BufferDescriptor {
        label: None,
        size: 256,
        usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        w::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(w::MapMode::Read, |_| {});
    gpu.device.poll(w::PollType::wait_indefinitely()).unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    [mapped[0], mapped[1], mapped[2], mapped[3]]
}

#[test]
fn every_frame_sees_its_own_uniform() {
    let Some(gpu) = gpu() else {
        return;
    };
    let device = &gpu.device;
    let format = w::TextureFormat::Rgba8Unorm;
    let pipeline = wallpaper_engine::render::pipeline(
        device,
        format,
        SHADER,
        "vs",
        "fs",
        None,
        w::PrimitiveTopology::TriangleList,
    );
    let mut uniform = Uniform::new(device, 16, "ring test");
    let expected = if ring::mappable(device) {
        ring::SLOTS
    } else {
        1
    };
    assert_eq!(uniform.buffers().len(), expected);
    let groups = uniform.bind(|b| wallpaper_engine::render::bind(device, &pipeline, b));
    let texture = device.create_texture(&w::TextureDescriptor {
        label: None,
        size: w::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&w::TextureViewDescriptor::default());
    let scope = device.push_error_scope(w::ErrorFilter::Validation);
    let mut used = std::collections::BTreeSet::new();
    for frame in 0..12u8 {
        let value = f32::from(frame * 20) / 255.;
        let color = [value, 1. - value, 0.5, 1.];
        let mut encoder = device.create_command_encoder(&w::CommandEncoderDescriptor::default());
        {
            let mut pass = wallpaper_engine::render::begin_pass(&mut encoder, &view);
            let slot = uniform.write(&gpu.queue, bytemuck::cast_slice(&color));
            used.insert(slot);
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &groups[slot], &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        uniform.submitted();
        let got = read(&gpu, &texture);
        let want = color.map(|c| (c * 255.).round() as u8);
        for (g, w) in got.iter().zip(want) {
            assert!(g.abs_diff(w) <= 1, "frame {frame}: {got:?} != {want:?}");
        }
    }
    assert!(pollster::block_on(scope.pop()).is_none());
    assert!(!used.is_empty() && used.len() <= expected);
}
