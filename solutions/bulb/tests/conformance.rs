use bulb::{spectrum::Spectrum, Scene};

const STATION: &str = include_str!("fixtures/station.txt");
const SPECTRUM: &str = include_str!("fixtures/spectrum.txt");
const STATION_GOLDEN: &str = include_str!("fixtures/station.golden");
const SPECTRUM_GOLDEN: &str = include_str!("fixtures/spectrum.golden");
const COLUMNS: [usize; 25] = [
    2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 44, 46, 48, 49, 50, 52, 53, 54, 56, 57, 58, 63,
];
const EVERY: u32 = 5;
const TOLERANCE: f32 = 2e-3;

extern "C" {
    fn bulb_create(rate: u32, channels: u32) -> u64;
    fn bulb_destroy(id: u64) -> i32;
    fn bulb_controls(id: u64, input: *const [f32; 10]) -> i32;
    fn bulb_gap(id: u64) -> i32;
    fn bulb_track(id: u64, key: *const u8, len: u32, playing: u32, loudness: f32) -> i32;
    fn bulb_sample(id: u64, time_us: u64, aspect: f32, output: *mut [f32; 64]) -> i32;
}

enum Op {
    Track(bool, f32, String),
    Frame([f32; 10]),
    Gap,
    Bands(Vec<f32>),
    Step,
}

fn parse(text: &str) -> Vec<Op> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let (head, rest) = line.split_once(' ').unwrap_or((line, ""));
            let numbers = || rest.split(' ').map(|x| x.parse::<f32>().unwrap());
            match head {
                "track" => {
                    let mut parts = rest.splitn(3, ' ');
                    let playing = parts.next().unwrap() == "1";
                    let loudness = parts.next().unwrap().parse().unwrap();
                    Op::Track(playing, loudness, parts.next().unwrap_or("").to_owned())
                }
                "f" => Op::Frame(numbers().collect::<Vec<_>>().try_into().unwrap()),
                "g" => Op::Gap,
                "s" => Op::Bands(numbers().collect()),
                "t" => Op::Step,
                _ => panic!("unknown op {head}"),
            }
        })
        .collect()
}

fn row(u: &[f32; 64]) -> Vec<f32> {
    COLUMNS.iter().map(|&i| u[i]).collect()
}

fn scene_rows(ops: &[Op]) -> Vec<Vec<f32>> {
    let mut scene = Scene::new();
    let mut spectrum = Spectrum::default();
    let mut tick = 0u32;
    let mut rows = Vec::new();
    for op in ops {
        match op {
            Op::Track(playing, loudness, key) => {
                let seed = bulb::pipeline::track_seed(key.as_bytes());
                scene.set_track(seed, bulb::pipeline::track_energy(*playing, *loudness));
                continue;
            }
            Op::Frame(v) => scene.push(*v),
            Op::Gap | Op::Step => scene.gap(),
            Op::Bands(b) => match spectrum.push(b) {
                Some(v) => scene.push(v),
                None => scene.gap(),
            },
        }
        tick += 1;
        if tick.is_multiple_of(EVERY) {
            rows.push(row(
                &scene.sample((u64::from(tick) * 10_000) as f32 * 1e-6, 1.)
            ));
        }
    }
    rows
}

fn abi_rows(ops: &[Op]) -> Vec<Vec<f32>> {
    let id = unsafe { bulb_create(0, 0) };
    assert_ne!(id, 0);
    let mut tick = 0u64;
    let mut rows = Vec::new();
    let mut out = [0f32; 64];
    for op in ops {
        let status = match op {
            Op::Track(playing, loudness, key) => {
                let status = unsafe {
                    bulb_track(
                        id,
                        key.as_ptr(),
                        key.len() as u32,
                        u32::from(*playing),
                        *loudness,
                    )
                };
                assert_eq!(status, 0);
                continue;
            }
            Op::Frame(v) => unsafe { bulb_controls(id, v) },
            Op::Gap => unsafe { bulb_gap(id) },
            Op::Bands(_) | Op::Step => panic!("spectrum ops are not part of the C ABI"),
        };
        assert_eq!(status, 0);
        tick += 1;
        if tick.is_multiple_of(u64::from(EVERY)) {
            assert_eq!(unsafe { bulb_sample(id, tick * 10_000, 1., &mut out) }, 0);
            rows.push(row(&out));
        }
    }
    assert_eq!(unsafe { bulb_destroy(id) }, 0);
    rows
}

fn render(rows: &[Vec<f32>]) -> String {
    rows.iter()
        .map(|r| {
            r.iter()
                .map(|x| format!("{x:.4}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn compare(name: &str, rows: &[Vec<f32>], golden: &str) {
    if let Ok(dir) = std::env::var("BULB_BLESS") {
        std::fs::write(format!("{dir}/{name}.golden"), render(rows)).unwrap();
        return;
    }
    let expected: Vec<Vec<f32>> = golden
        .lines()
        .map(|l| l.split(' ').map(|x| x.parse().unwrap()).collect())
        .collect();
    assert_eq!(expected.len(), rows.len(), "{name} row count");
    for (i, (want, got)) in expected.iter().zip(rows).enumerate() {
        for (c, (w, g)) in want.iter().zip(got).enumerate() {
            assert!(
                (w - g).abs() <= TOLERANCE,
                "{name} row {i} column {}: golden {w} got {g}",
                COLUMNS[c]
            );
        }
    }
}

#[test]
fn station_features_match_golden_through_scene_and_c_abi() {
    let ops = parse(STATION);
    let direct = scene_rows(&ops);
    assert_eq!(direct, abi_rows(&ops));
    compare("station", &direct, STATION_GOLDEN);
}

#[test]
fn wallpaper_spectrum_matches_golden() {
    let ops = parse(SPECTRUM);
    compare("spectrum", &scene_rows(&ops), SPECTRUM_GOLDEN);
}

#[test]
fn quiet_spectrum_still_moves_the_bulb() {
    let ops = parse(SPECTRUM);
    let rows = scene_rows(&ops);
    let size = COLUMNS.iter().position(|&c| c == 44).unwrap();
    let starts = COLUMNS.iter().position(|&c| c == 12).unwrap();
    let live = &rows[..48];
    let peak = live.iter().map(|r| r[size]).fold(0., f32::max);
    let beats = live.iter().filter(|r| r[starts] > 0.2).count();
    assert!(peak > 0.12, "size pulse {peak}");
    assert!(beats >= 4, "beats {beats}");
}

#[test]
fn underrun_holds_then_fades_into_ambient() {
    let ops = parse(STATION);
    let rows = scene_rows(&ops);
    let low = COLUMNS.iter().position(|&c| c == 4).unwrap();
    let accent = COLUMNS.iter().position(|&c| c == 11).unwrap();
    let held = &rows[90..96];
    assert!(held.iter().all(|r| r[accent] < 0.05));
    let ambient = &rows[214..220];
    assert!(ambient.iter().all(|r| r[low] < 0.6));
}
