use bulb_engine::audio::Silent;
use bulb_engine::config::Config;
use bulb_engine::engine::{CLOCK_SLOT, Engine, HUD_SLOT};
use bulb_engine::fetch::Shared;
use bulb_engine::hud::data::Snapshot;
use bulb_engine::hud::text::Fonts;
use bulb_engine::snapshot::{self, Options};
use bulb_engine::stage::Viewport;

const ALERTS: &str = include_str!("../core/testdata/hud-alerts.json");

fn gpu_available() -> bool {
    let instance = bulb_engine::host::gpu::instance();
    pollster::block_on(bulb_engine::host::gpu::open(instance, None)).is_ok()
}

fn mean(rgba: &[u8], width: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> [f64; 3] {
    let mut sum = [0f64; 3];
    let mut n = 0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * width + x) * 4) as usize;
            for c in 0..3 {
                sum[c] += f64::from(rgba[i + c]);
            }
            n += 1.;
        }
    }
    sum.map(|s| s / n)
}

#[test]
fn renders_offscreen_when_an_adapter_exists() {
    if !gpu_available() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    let shared = Shared::new(true);
    shared.record(
        Snapshot::parse(ALERTS.as_bytes()),
        bulb_engine::fetch::unix_now(),
    );
    let (width, height) = (640, 360);
    let opts = Options {
        width,
        height,
        scale: 1.,
        clock: true,
        fetch: false,
    };
    let rgba = snapshot::render(
        Config::default(),
        bulb_engine::registry(),
        shared,
        Fonts::system(),
        &opts,
    )
    .unwrap();
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    let corner = mean(&rgba, width, 0, height - 20, 20, height);
    assert!(corner.iter().all(|c| *c < 20.), "{corner:?}");
    let orb = mean(&rgba, width, 290, 190, 325, 230);
    assert!(
        orb.iter().sum::<f64>() > corner.iter().sum::<f64>() + 30.,
        "{orb:?} vs {corner:?}"
    );
    let mut bare = Config::default();
    bare.hud.enabled = false;
    bare.clock.enabled = false;
    let first = snapshot::render(
        bare.clone(),
        bulb_engine::registry(),
        Shared::new(false),
        Fonts::system(),
        &opts,
    )
    .unwrap();
    let second = snapshot::render(
        bare,
        bulb_engine::registry(),
        Shared::new(true),
        Fonts::system(),
        &opts,
    )
    .unwrap();
    assert!(first == second, "scene snapshot must be deterministic");
    let path = std::env::temp_dir().join(format!("bulb-engine-test-{}.png", std::process::id()));
    snapshot::write_png(&path, width, height, &rgba).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[1..4], b"PNG");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn rebuild_keeps_every_layer() {
    let Ok(gpu) = pollster::block_on(bulb_engine::host::gpu::open(
        bulb_engine::host::gpu::instance(),
        None,
    )) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let shared = Shared::new(true);
    shared.record(
        Snapshot::parse(ALERTS.as_bytes()),
        bulb_engine::fetch::unix_now(),
    );
    let mut engine = Engine::new(
        Config::default(),
        bulb_engine::registry(),
        Box::new(Silent),
        shared,
        Fonts::system(),
    );
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let v = Viewport {
        width: 2560,
        height: 1440,
        dpr: 1.,
    };
    let mut now = 1.;
    let first = engine.attach(&gpu.device, format);
    engine.panels(first, &gpu.device, &gpu.queue, v, now, false);
    assert!(engine.has_panel(first, HUD_SLOT));
    assert!(engine.has_panel(first, CLOCK_SLOT));
    for _ in 0..3 {
        now += 5.;
        engine.detach(first);
        let next = engine.attach(&gpu.device, format);
        engine.panels(next, &gpu.device, &gpu.queue, v, now, false);
        assert!(engine.has_panel(next, HUD_SLOT));
        assert!(engine.has_panel(next, CLOCK_SLOT));
    }
}

#[test]
fn lock_snapshot_keeps_weather_without_the_clock() {
    let Ok(gpu) = pollster::block_on(bulb_engine::host::gpu::open(
        bulb_engine::host::gpu::instance(),
        None,
    )) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let shared = Shared::new(true);
    shared.record(
        Snapshot::parse(ALERTS.as_bytes()),
        bulb_engine::fetch::unix_now(),
    );
    let mut engine = Engine::new(
        Config::default(),
        bulb_engine::registry(),
        Box::new(Silent),
        shared,
        Fonts::system(),
    );
    engine.show_clock = false;
    assert!(
        engine
            .contents(bulb_engine::fetch::unix_now())
            .weather
            .is_some()
    );
    let view = engine.attach(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
    let v = Viewport {
        width: 2560,
        height: 1440,
        dpr: 1.,
    };
    engine.panels(view, &gpu.device, &gpu.queue, v, 1., true);
    assert!(engine.has_panel(view, CLOCK_SLOT));
}

fn shader_config(file: Option<std::path::PathBuf>) -> Config {
    let mut config = Config::default();
    config.hud.enabled = false;
    config.clock.enabled = false;
    config.wallpaper.name = "shader".into();
    config.shader.file = file;
    config
}

#[test]
fn shader_wallpaper_renders_and_falls_back_on_bad_wgsl() {
    if !gpu_available() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    let opts = Options {
        width: 320,
        height: 180,
        scale: 1.,
        clock: false,
        fetch: false,
    };
    let render = |config: Config| {
        snapshot::render(
            config,
            bulb_engine::registry(),
            Shared::new(false),
            Fonts::system(),
            &opts,
        )
        .unwrap()
    };
    let built_in = render(shader_config(None));
    assert!(built_in.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    let centre = mean(&built_in, 320, 150, 70, 170, 90);
    assert!(centre.iter().sum::<f64>() > 30., "{centre:?}");
    let mut bulb = shader_config(None);
    bulb.wallpaper.name = "bulb".into();
    let bulb = render(bulb);
    assert!(built_in != bulb);
    let dir = std::env::temp_dir().join(format!("bulb-engine-shader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let red = dir.join("red.wgsl");
    std::fs::write(
        &red,
        "@fragment fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f { return vec4f(1., 0., 0., 1.); }",
    )
    .unwrap();
    let solid = render(shader_config(Some(red)));
    assert!(
        solid
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [255, 0, 0, 255])
    );
    let broken = dir.join("broken.wgsl");
    std::fs::write(&broken, "@fragment fn fs_main() -> nonsense {").unwrap();
    assert!(render(shader_config(Some(broken))) == built_in);
    std::fs::remove_dir_all(&dir).unwrap();
}
