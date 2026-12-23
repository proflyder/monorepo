use std::path::{Path, PathBuf};
use wallpaper_engine::audio::Silent;
use wallpaper_engine::config::Config;
use wallpaper_engine::engine::Engine;
use wallpaper_engine::fetch::Shared;
use wallpaper_engine::hud::text::Fonts;
use wallpaper_engine::snapshot::{self, Options};
use wallpaper_engine::stage::Viewport;
use wallpaper_engine::wallpaper::package::PackageWallpaper;
use wallpaper_engine::wallpaper::{FrameContext, Registry, Signal, Wallpaper};
use wgpu as w;

const AURORA: &[(&str, &str)] = &[
    (
        "wallpaper.toml",
        include_str!("../../wallpapers/packages/aurora/wallpaper.toml"),
    ),
    (
        "aurora.wgsl",
        include_str!("../../wallpapers/packages/aurora/aurora.wgsl"),
    ),
];

const ECHO: &[(&str, &str)] = &[
    (
        "wallpaper.toml",
        include_str!("../../wallpapers/packages/echo/wallpaper.toml"),
    ),
    (
        "trail.wgsl",
        include_str!("../../wallpapers/packages/echo/trail.wgsl"),
    ),
    (
        "screen.wgsl",
        include_str!("../../wallpapers/packages/echo/screen.wgsl"),
    ),
];

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "wallpaper-engine-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn package(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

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

fn config(name: &str, dir: &Path) -> Config {
    let mut config = Config::default();
    config.hud.enabled = false;
    config.clock.enabled = false;
    config.wallpaper.name = name.into();
    config.wallpaper.dir = Some(dir.to_path_buf());
    config
}

const OPTS: Options = Options {
    width: 320,
    height: 180,
    scale: 1.,
    clock: false,
    fetch: false,
};

fn render(config: Config) -> Vec<u8> {
    snapshot::render(
        config,
        Registry::core(),
        Shared::new(false),
        Fonts::system(),
        &OPTS,
    )
    .unwrap()
}

fn lit(rgba: &[u8]) -> usize {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) > 60)
        .count()
}

#[test]
fn example_packages_render_deterministic_snapshots() {
    if gpu().is_none() {
        return;
    }
    let scratch = Scratch::new("examples");
    scratch.package("aurora", AURORA);
    scratch.package("echo", ECHO);
    let built_in = render(config("shader", &scratch.0));
    for name in ["aurora", "echo"] {
        let first = render(config(name, &scratch.0));
        let second = render(config(name, &scratch.0));
        assert!(first == second, "{name}: snapshot must be deterministic");
        assert!(first.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert!(first != built_in, "{name}: rendered the fallback");
        assert!(lit(&first) > 50, "{name}: {} lit pixels", lit(&first));
    }
    let by_path = render(config(
        &scratch.0.join("aurora").display().to_string(),
        Path::new("/nonexistent"),
    ));
    assert!(by_path == render(config("aurora", &scratch.0)));
}

#[test]
fn broken_packages_fall_back_to_the_default_wallpaper() {
    if gpu().is_none() {
        return;
    }
    let scratch = Scratch::new("broken");
    let built_in = render(config("shader", &scratch.0));
    scratch.package(
        "syntax",
        &[
            ("wallpaper.toml", "[[pass]]\nshader = \"a.wgsl\"\n"),
            ("a.wgsl", "@fragment fn fs_main( -> {"),
        ],
    );
    scratch.package(
        "graph",
        &[(
            "wallpaper.toml",
            "[[pass]]\nshader = \"a.wgsl\"\ninputs = [\"nothing\"]\n",
        )],
    );
    scratch.package(
        "escape",
        &[("wallpaper.toml", "[[pass]]\nshader = \"../a.wgsl\"\n")],
    );
    for name in ["syntax", "graph", "escape", "missing"] {
        assert!(
            render(config(name, &scratch.0)) == built_in,
            "{name} did not fall back"
        );
    }
}

fn frames(engine: &mut Engine, gpu: &wallpaper_engine::host::gpu::Gpu, count: u32) -> Vec<u8> {
    let format = w::TextureFormat::Rgba8Unorm;
    let v = Viewport {
        width: 160,
        height: 90,
        dpr: 1.,
    };
    let id = engine.attach(&gpu.device, format);
    let texture = gpu.device.create_texture(&w::TextureDescriptor {
        label: Some("frames"),
        size: w::Extent3d {
            width: v.width,
            height: v.height,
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
    for i in 0..count {
        let now = 1. + f64::from(i) / 30.;
        engine.advance(now);
        let mut encoder = gpu
            .device
            .create_command_encoder(&w::CommandEncoderDescriptor::default());
        engine.encode(id, &gpu.queue, &mut encoder, &texture, v, now);
        gpu.queue.submit([encoder.finish()]);
        engine.submitted(id);
    }
    let row =
        (4 * v.width).div_ceil(w::COPY_BYTES_PER_ROW_ALIGNMENT) * w::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&w::BufferDescriptor {
        label: Some("frames readback"),
        size: u64::from(row * v.height),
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
                bytes_per_row: Some(row),
                rows_per_image: Some(v.height),
            },
        },
        w::Extent3d {
            width: v.width,
            height: v.height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(w::MapMode::Read, |_| {});
    gpu.device.poll(w::PollType::wait_indefinitely()).unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut rgba = Vec::new();
    for y in 0..v.height as usize {
        let start = y * row as usize;
        rgba.extend_from_slice(&mapped[start..start + 4 * v.width as usize]);
    }
    rgba
}

#[test]
fn feedback_targets_accumulate_across_frames() {
    let Some(gpu) = gpu() else {
        return;
    };
    let scratch = Scratch::new("feedback");
    scratch.package("echo", ECHO);
    let engine = || {
        Engine::new(
            config("echo", &scratch.0),
            Registry::core(),
            Box::new(Silent),
            Shared::new(false),
            Fonts::system(),
        )
    };
    let one = lit(&frames(&mut engine(), &gpu, 1));
    let many = lit(&frames(&mut engine(), &gpu, 90));
    assert!(one > 0, "{one}");
    assert!(many > one * 2, "trail did not grow: {one} -> {many}");
}

#[test]
fn packages_reload_on_change_and_keep_the_last_good_version() {
    let scratch = Scratch::new("reload");
    let dir = scratch.package("aurora", AURORA);
    let mut wallpaper = PackageWallpaper::load("aurora", &dir).unwrap();
    assert!(!wallpaper.reload_if_changed());
    let manifest = AURORA[0].1.replace("speed = 0.08", "speed = 0.5");
    std::fs::write(dir.join("wallpaper.toml"), &manifest).unwrap();
    assert!(wallpaper.reload_if_changed());
    assert_eq!(wallpaper.generation(), 1);
    assert_eq!(wallpaper.package().params[1].0, "speed");
    assert!((wallpaper.package().params[1].1[0] - 0.5).abs() < 1e-6);
    std::fs::write(dir.join("aurora.wgsl"), "@fragment fn fs_main( -> {").unwrap();
    assert!(!wallpaper.reload_if_changed());
    assert_eq!(wallpaper.generation(), 1);
    assert!((wallpaper.package().params[1].1[0] - 0.5).abs() < 1e-6);
}

fn draw(wallpaper: &mut PackageWallpaper, slot: usize, gpu: &wallpaper_engine::host::gpu::Gpu) {
    let signal = Signal::default();
    let frame = FrameContext {
        viewport: Viewport {
            width: 64,
            height: 36,
            dpr: 1.,
        },
        now: 1.,
        scene_time: 1.,
        signal: &signal,
        progress: None,
    };
    let view = gpu
        .device
        .create_texture(&w::TextureDescriptor {
            label: Some("reload"),
            size: w::Extent3d {
                width: frame.viewport.width,
                height: frame.viewport.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba8Unorm,
            usage: w::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&w::TextureViewDescriptor::default());
    let scope = gpu.device.push_error_scope(w::ErrorFilter::Validation);
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    wallpaper.encode(slot, &gpu.queue, &mut encoder, &frame);
    let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
        label: Some("reload"),
        color_attachments: &[Some(w::RenderPassColorAttachment {
            view: &view,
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
    wallpaper.render(slot, &gpu.queue, &mut pass, &frame);
    drop(pass);
    gpu.queue.submit([encoder.finish()]);
    wallpaper.submitted(slot);
    assert_eq!(
        pollster::block_on(scope.pop()).map(|e| e.to_string()),
        None,
        "drawing after a reload"
    );
}

#[test]
fn a_version_the_gpu_rejects_leaves_the_previous_one_drawing() {
    let Some(gpu) = gpu() else {
        return;
    };
    let scratch = Scratch::new("rejected");
    let dir = scratch.package("wallpaper", &[("wallpaper.toml", AURORA[0].1), AURORA[1]]);
    let mut wallpaper = PackageWallpaper::load("wallpaper", &dir).unwrap();
    let slot = wallpaper
        .attach(&gpu.device, w::TextureFormat::Rgba8Unorm)
        .unwrap();
    draw(&mut wallpaper, slot, &gpu);
    assert_eq!(wallpaper.package().passes.len(), 1);

    let integers = "@fragment\nfn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4u {\n    return vec4u(vec3f(textureLoad(trail, vec2i(pos.xy), 0).rgb).xyzz);\n}\n";
    scratch.package(
        "wallpaper",
        &[
            ECHO[0],
            ("trail.wgsl", ECHO[1].1),
            ("screen.wgsl", integers),
        ],
    );
    assert!(wallpaper.reload_if_changed());
    assert_eq!(wallpaper.package().passes.len(), 2);
    draw(&mut wallpaper, slot, &gpu);
    assert_eq!(wallpaper.package().passes.len(), 1);
    draw(&mut wallpaper, slot, &gpu);
    assert!(!wallpaper.reload_if_changed());

    scratch.package("wallpaper", &[("screen.wgsl", ECHO[2].1)]);
    assert!(wallpaper.reload_if_changed());
    draw(&mut wallpaper, slot, &gpu);
    draw(&mut wallpaper, slot, &gpu);
    assert_eq!(wallpaper.package().passes.len(), 2);
}
