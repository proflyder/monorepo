use bulb_engine::audio::Silent;
use bulb_engine::config::Config;
use bulb_engine::engine::{CLOCK_SLOT, Engine};
use bulb_engine::fetch::Shared;
use bulb_engine::hud::data::Snapshot;
use bulb_engine::hud::icons::Seg;
use bulb_engine::hud::layout::{Block, Measure, Op, Rgba};
use bulb_engine::hud::text::Fonts;
use bulb_engine::snapshot::{self, FORMAT, WARM_UP_STEPS};
use bulb_engine::stage::Viewport;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use wgpu as w;

const HEALTHY: &str = include_str!("../core/testdata/hud-healthy.json");

struct Gpu {
    device: w::Device,
    queue: w::Queue,
}

fn render(gpu: &Gpu, engine: &mut Engine, v: Viewport, now: f64) -> Vec<u8> {
    let id = engine.attach(&gpu.device, FORMAT);
    engine.panels(id, &gpu.device, &gpu.queue, v, now, true);
    let texture = gpu.device.create_texture(&w::TextureDescriptor {
        label: None,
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
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    engine.encode(id, &gpu.queue, &mut encoder, &texture, v, now);
    gpu.queue.submit([encoder.finish()]);
    engine.submitted(id);
    engine.settle(id, &gpu.device, &gpu.queue, v, now);
    let mut encoder = gpu
        .device
        .create_command_encoder(&w::CommandEncoderDescriptor::default());
    engine.encode(id, &gpu.queue, &mut encoder, &texture, v, now);
    gpu.queue.submit([encoder.finish()]);
    snapshot::read_texture(&gpu.device, &gpu.queue, &texture, v.width, v.height).unwrap()
}

fn linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: [f64; 3]) -> f64 {
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

fn contrast(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[derive(Clone, Copy)]
struct Area {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

fn area_of(op: &Op, fonts: &mut Fonts) -> Option<(Area, Rgba, &'static str)> {
    let a = |x0: f32, y0: f32, x1: f32, y1: f32| Area { x0, y0, x1, y1 };
    match op {
        Op::Text {
            x,
            y,
            text,
            style,
            color,
        } => {
            let w = fonts.width(text, style);
            Some((a(*x, *y, x + w, y + style.line), *color, "text"))
        }
        Op::Fill { rect, top, .. } => Some((
            a(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h),
            *top,
            "fill",
        )),
        Op::Border { rect, color, .. } => Some((
            a(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h),
            *color,
            "border",
        )),
        Op::Disc { c, r, color } => Some((a(c.0 - r, c.1 - r, c.0 + r, c.1 + r), *color, "disc")),
        Op::Line {
            a: p, b: q, color, ..
        } => Some((
            a(
                p.0.min(q.0),
                p.1.min(q.1),
                p.0.max(q.0) + 1.,
                p.1.max(q.1) + 1.,
            ),
            *color,
            "line",
        )),
        Op::Path { segs, color, .. } => {
            let mut b = a(f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for s in segs {
                let points: &[(f32, f32)] = match *s {
                    Seg::Move(x, y) | Seg::Line(x, y) => &[(x, y)],
                    Seg::Cubic(a, b2, c, d, e, f) => &[(a, b2), (c, d), (e, f)],
                    Seg::Close => &[],
                };
                for &(x, y) in points {
                    b.x0 = b.x0.min(x);
                    b.y0 = b.y0.min(y);
                    b.x1 = b.x1.max(x);
                    b.y1 = b.y1.max(y);
                }
            }
            (b.x0 <= b.x1).then_some((b, *color, "path"))
        }
        Op::InsetGlow { .. } => None,
    }
}

fn name_of(op: &Op, kind: &str) -> String {
    match op {
        Op::Text { text, .. } => text.chars().take(14).collect(),
        Op::Fill { rect, .. } if rect.h <= 2.5 && rect.w < 100. => "bar".to_owned(),
        Op::Fill { rect, .. } if rect.h <= 1.5 => "rule".to_owned(),
        Op::Border { rect, .. } if rect.w > 200. => "frame".to_owned(),
        Op::Border { .. } => "chip".to_owned(),
        Op::Path { segs, .. } if segs.len() <= 4 => "mark".to_owned(),
        Op::Path { .. } => "icon/spark".to_owned(),
        _ => kind.to_owned(),
    }
}

struct Row {
    names: Vec<String>,
    color: Rgba,
    min: f64,
    median: f64,
    bg: [f64; 3],
}

fn report(
    blocks: &[(usize, (f32, f32), f32, Block)],
    bg: &[u8],
    v: Viewport,
    opacity: f32,
    fonts: &mut Fonts,
) -> Vec<Row> {
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for (slot, origin, scale, block) in blocks {
        let backdrop = block.items.iter().find_map(|i| match &i.op {
            Op::Fill { rect, top, bottom } if rect.w * rect.h > 0.2 * block.w * block.h => {
                let shade = i.glows.first().map(|g| g.color);
                match shade {
                    Some(g) if top.a < g.a => Some((g, g, rect.h)),
                    _ => Some((*top, *bottom, rect.h)),
                }
            }
            _ => None,
        });
        for item in &block.items {
            let Some((area, color, kind)) = area_of(&item.op, fonts) else {
                continue;
            };
            if kind == "fill" && (area.x1 - area.x0) * (area.y1 - area.y0) > 0.2 * block.w * block.h
            {
                continue;
            }
            let px = |x: f32, y: f32| (origin.0 + x * scale, origin.1 + y * scale);
            let (x0, y0) = px(area.x0, area.y0);
            let (x1, y1) = px(area.x1, area.y1);
            let (x0, y0) = (x0.floor().max(0.) as u32, y0.floor().max(0.) as u32);
            let x1 = (x1.ceil() as u32).clamp(x0 + 1, v.width);
            let y1 = (y1.ceil() as u32).clamp(y0 + 1, v.height);
            let a = f64::from(color.a * opacity);
            let fg = [color.r, color.g, color.b].map(f64::from);
            let mut values = Vec::new();
            let mut worst_bg = [0.; 3];
            let mut worst = f64::MAX;
            for y in y0..y1.min(v.height) {
                for x in x0..x1.min(v.width) {
                    let edge = x <= x0 + 1 || x + 2 >= x1 || y <= y0 + 1 || y + 2 >= y1;
                    if kind == "border" && !edge {
                        continue;
                    }
                    let i = ((y * v.width + x) * 4) as usize;
                    let mut b = [0, 1, 2].map(|c| f64::from(bg[i + c]) / 255.);
                    if let Some((top, bottom, h)) = backdrop {
                        let t = (((y as f32 - origin.1) / scale) / h).clamp(0., 1.);
                        let mix = |p: f32, q: f32| f64::from(p + (q - p) * t);
                        let ba = mix(top.a, bottom.a) * f64::from(opacity);
                        let bc = [
                            mix(top.r, bottom.r),
                            mix(top.g, bottom.g),
                            mix(top.b, bottom.b),
                        ];
                        b = [0, 1, 2].map(|c| bc[c] * ba + b[c] * (1. - ba));
                    }
                    let mixed = [0, 1, 2].map(|c| fg[c] * a + b[c] * (1. - a));
                    let k = contrast(luminance(mixed), luminance(b));
                    if k < worst {
                        worst = k;
                        worst_bg = b;
                    }
                    values.push(k);
                }
            }
            values.sort_by(f64::total_cmp);
            let median = values[values.len() / 2];
            let panel = if *slot == CLOCK_SLOT { "L" } else { "R" };
            let key = format!(
                "{panel} {kind} {:02x}{:02x}{:02x}/{:.2}",
                (color.r * 255.).round() as u8,
                (color.g * 255.).round() as u8,
                (color.b * 255.).round() as u8,
                color.a
            );
            let row = rows.entry(key).or_insert(Row {
                names: Vec::new(),
                color,
                min: f64::MAX,
                median: f64::MAX,
                bg: worst_bg,
            });
            let name = name_of(&item.op, kind);
            if !row.names.contains(&name) && row.names.len() < 4 {
                row.names.push(name);
            }
            if worst < row.min {
                row.min = worst;
                row.bg = worst_bg;
            }
            row.median = row.median.min(median);
        }
    }
    let mut out: Vec<Row> = rows.into_values().collect();
    out.sort_by(|a, b| a.min.total_cmp(&b.min));
    out
}

fn table(title: &str, rows: &[Row]) -> String {
    let mut s = format!(
        "### {title}\n\n| elements | color/alpha | worst bg | min | median |\n|---|---|---|---|---|\n"
    );
    for r in rows {
        let hex = |c: [f64; 3]| {
            format!(
                "#{:02x}{:02x}{:02x}",
                (c[0] * 255.).round() as u8,
                (c[1] * 255.).round() as u8,
                (c[2] * 255.).round() as u8
            )
        };
        let _ = writeln!(
            s,
            "| {} | {}/{:.2} | {} | {:.2} | {:.2} |",
            r.names.join(", "),
            hex([r.color.r, r.color.g, r.color.b].map(f64::from)),
            r.color.a,
            hex(r.bg),
            r.min,
            r.median
        );
    }
    s
}

#[test]
#[ignore = "writes a contrast report; set HUD_REPORT_DIR"]
fn hud_contrast_report() {
    let Some(dir) = std::env::var_os("HUD_REPORT_DIR").map(PathBuf::from) else {
        return;
    };
    let tag = std::env::var("HUD_REPORT_TAG").unwrap_or_else(|_| "current".into());
    let palette = std::env::var("HUD_REPORT_PALETTE").ok();
    let adaptive = std::env::var("HUD_REPORT_ADAPTIVE").map_or(true, |v| v != "0");
    let gpu = pollster::block_on(bulb_engine::host::gpu::open(
        bulb_engine::host::gpu::instance(),
        None,
    ))
    .unwrap();
    let gpu = Gpu {
        device: gpu.device,
        queue: gpu.queue,
    };
    let now = f64::from(WARM_UP_STEPS) * 0.01;
    let mut md = String::new();
    for (name, width, height, dpr) in [("wide", 2560, 1440, 1.), ("glow", 800, 800, 1.)] {
        let v = Viewport { width, height, dpr };
        let mut config = Config::default();
        if let Some(p) = &palette {
            config.hud.palette = p.parse().unwrap();
        }
        config.hud.adaptive = adaptive;
        let shared = Shared::new(true);
        shared.record(
            Snapshot::parse(HEALTHY.as_bytes()),
            bulb_engine::fetch::unix_now(),
        );
        let mut engine = Engine::new(
            config.clone(),
            bulb_engine::registry(),
            Box::new(Silent),
            shared,
            Fonts::system(),
        );
        engine.snapshot_stamp = Some("SNAP 01:24:37".into());
        engine.warm_up(WARM_UP_STEPS);
        let shot = render(&gpu, &mut engine, v, now);
        let blocks = engine.panel_blocks(0, now);
        let mut bare = config.clone();
        bare.hud.enabled = false;
        bare.clock.enabled = false;
        let mut empty = Engine::new(
            bare,
            bulb_engine::registry(),
            Box::new(Silent),
            Shared::new(false),
            Fonts::system(),
        );
        empty.warm_up(WARM_UP_STEPS);
        let bg = render(&gpu, &mut empty, v, now);
        let png = dir.join(format!("{tag}-{name}.png"));
        snapshot::write_png(&png, width, height, &shot).unwrap();
        let rows = report(
            &blocks,
            &bg,
            v,
            config.hud.opacity / 100.,
            &mut Fonts::system(),
        );
        md += &table(&format!("{tag} {name} {width}x{height}"), &rows);
        md.push('\n');
    }
    write(&dir.join(format!("{tag}.md")), &md);
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn frame_times(gpu: &Gpu, adaptive: bool, frames: u32) -> (f64, f64, u64) {
    let v = Viewport {
        width: 2560,
        height: 1440,
        dpr: 1.,
    };
    let mut config = Config::default();
    config.hud.adaptive = adaptive;
    let shared = Shared::new(true);
    shared.record(
        Snapshot::parse(HEALTHY.as_bytes()),
        bulb_engine::fetch::unix_now(),
    );
    let mut engine = Engine::new(
        config,
        bulb_engine::registry(),
        Box::new(Silent),
        shared,
        Fonts::system(),
    );
    let id = engine.attach(&gpu.device, FORMAT);
    let texture = gpu.device.create_texture(&w::TextureDescriptor {
        label: None,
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
    let mut cpu = 0.;
    let start = std::time::Instant::now();
    for i in 0..frames {
        let now = 1. + f64::from(i) / 60.;
        engine.advance(now);
        let t = std::time::Instant::now();
        engine.panels(id, &gpu.device, &gpu.queue, v, now, false);
        let mut encoder = gpu
            .device
            .create_command_encoder(&w::CommandEncoderDescriptor::default());
        engine.encode(id, &gpu.queue, &mut encoder, &texture, v, now);
        gpu.queue.submit([encoder.finish()]);
        engine.submitted(id);
        cpu += t.elapsed().as_secs_f64();
        gpu.device.poll(w::PollType::wait_indefinitely()).unwrap();
    }
    let total = start.elapsed().as_secs_f64();
    (
        cpu / f64::from(frames),
        total / f64::from(frames),
        engine.frames,
    )
}

#[test]
#[ignore = "measures the cost of background sampling; set HUD_REPORT_DIR"]
fn probe_cost() {
    let Some(dir) = std::env::var_os("HUD_REPORT_DIR").map(PathBuf::from) else {
        return;
    };
    let gpu = pollster::block_on(bulb_engine::host::gpu::open(
        bulb_engine::host::gpu::instance(),
        None,
    ))
    .unwrap();
    let gpu = Gpu {
        device: gpu.device,
        queue: gpu.queue,
    };
    let frames = 1200;
    let mut md = String::from("| mode | cpu ms/frame | cpu+gpu ms/frame |\n|---|---|---|\n");
    for round in 0..2 {
        for adaptive in [false, true] {
            let (cpu, total, _) = frame_times(&gpu, adaptive, frames);
            if round == 1 {
                let _ = writeln!(
                    md,
                    "| {} | {:.4} | {:.4} |",
                    if adaptive { "adaptive" } else { "static" },
                    cpu * 1e3,
                    total * 1e3
                );
            }
        }
    }
    write(&dir.join("probe-cost.md"), &md);
}
