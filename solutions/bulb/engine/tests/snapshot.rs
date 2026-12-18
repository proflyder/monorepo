use bulb_engine::config::Config;
use bulb_engine::fetch::Shared;
use bulb_engine::hud::data::Snapshot;
use bulb_engine::hud::text::Fonts;
use bulb_engine::snapshot::{self, Options};

const ALERTS: &str = include_str!("../../tests/fixtures/hud-alerts.json");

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
    let rgba = snapshot::render(Config::default(), shared, Fonts::system(), &opts).unwrap();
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
    let first = snapshot::render(bare.clone(), Shared::new(false), Fonts::system(), &opts).unwrap();
    let second = snapshot::render(bare, Shared::new(true), Fonts::system(), &opts).unwrap();
    assert!(first == second, "scene snapshot must be deterministic");
    let path = std::env::temp_dir().join(format!("bulb-engine-test-{}.png", std::process::id()));
    snapshot::write_png(&path, width, height, &rgba).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[1..4], b"PNG");
    std::fs::remove_file(&path).unwrap();
}
