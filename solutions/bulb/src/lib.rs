pub mod audio;
#[cfg(not(target_arch = "wasm32"))]
mod ffi;
pub mod palette;
pub mod pipeline;
pub mod spectrum;
mod study;
use palette::Palette;
use pipeline::{Ambient, Conditioner, TUNING};
pub use study::{fixture, study, styled};
#[cfg(target_arch = "wasm32")]
mod wasm;

#[derive(Clone, Copy, Default)]
struct Hit {
    at: u32,
    power: f32,
    direction: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub chroma: f32,
    pub rays: f32,
    pub glow: f32,
    pub clarity: f32,
    pub optics: f32,
    pub reflections: f32,
}
impl Default for Look {
    fn default() -> Self {
        Self {
            chroma: 1.,
            rays: 1.,
            glow: 1.,
            clarity: 0.45,
            optics: 1.,
            reflections: 1.,
        }
    }
}
impl Look {
    pub fn from_array(v: [f32; 6]) -> Option<Self> {
        let limits = [(0., 1.), (0., 2.), (0., 2.), (0., 1.), (0., 2.), (0., 2.)];
        let ok = v
            .iter()
            .zip(limits)
            .all(|(x, (lo, hi))| x.is_finite() && (lo..=hi).contains(x));
        ok.then_some(Self {
            chroma: v[0],
            rays: v[1],
            glow: v[2],
            clarity: v[3],
            optics: v[4],
            reflections: v[5],
        })
    }
}
const SIZE: usize = 15;
pub const PHASE_PERIOD: f64 = 200. * std::f64::consts::PI;
fn wrapped(phase: f64) -> f32 {
    phase.rem_euclid(PHASE_PERIOD) as f32
}
fn seconds(tick: u32) -> f64 {
    f64::from(tick) * 0.01
}
#[derive(Clone, Copy, Default)]
struct Phases {
    flow: f64,
    slow: f64,
    sway: f64,
}
impl Phases {
    fn between(from: Self, to: Self, f: f32) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * f64::from(f);
        Self {
            flow: mix(from.flow, to.flow),
            slow: mix(from.slow, to.slow),
            sway: mix(from.sway, to.sway),
        }
    }
}
const HIT_SLOTS: usize = 7;
#[derive(Clone, Copy)]
pub struct Scene {
    tick: u32,
    current: [f32; 16],
    prev: [f32; 16],
    phases: Phases,
    last_phases: Phases,
    hits: [Hit; 9],
    accents: [Hit; 6],
    quiet: u32,
    drive: f32,
    last_drive: f32,
    section: f32,
    pub smoothing: f32,
    pub slope: f32,
    pub look: Look,
    conditioner: Conditioner,
    ambient: Ambient,
    palette: Palette,
    held: u32,
    last_input: [f32; 10],
    last_level: f32,
}
impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}
fn sat(v: f32) -> f32 {
    v.clamp(0., 1.)
}
pub const MIN_DRIVE: f32 = 0.01;
pub const MAX_DRIVE: f32 = 1.;
pub const DEFAULT_SLOPE: f32 = 9.;
pub fn response(level: f32, slope: f32) -> f32 {
    let x = if level.is_finite() { sat(level) } else { 0. };
    let k = if slope.is_finite() {
        slope.clamp(1., 20.)
    } else {
        DEFAULT_SLOPE
    };
    (MIN_DRIVE + (MAX_DRIVE - MIN_DRIVE) * (k * x / (1. + (k - 1.) * x)))
        .clamp(MIN_DRIVE, MAX_DRIVE)
}
fn ease(v: f32) -> f32 {
    let x = sat(v);
    x * x * (3. - 2. * x)
}
fn age(t: f64, h: Hit) -> f32 {
    (t - seconds(h.at)) as f32
}
pub fn attack(t: f32) -> f32 {
    let x = (t / 0.06).max(0.);
    x * (1. - x).exp()
}
impl Scene {
    pub fn new() -> Self {
        Self {
            tick: 0,
            current: [0.; 16],
            prev: [0.; 16],
            phases: Phases::default(),
            last_phases: Phases::default(),
            hits: [Hit::default(); 9],
            accents: [Hit::default(); 6],
            quiet: 150,
            drive: MIN_DRIVE,
            last_drive: MIN_DRIVE,
            section: 0.,
            smoothing: 0.5,
            slope: DEFAULT_SLOPE,
            look: Look::default(),
            conditioner: Conditioner::default(),
            ambient: Ambient::default(),
            palette: Palette::default(),
            held: pipeline::HOLD_TICKS + pipeline::FADE_TICKS,
            last_input: [0.; 10],
            last_level: 0.,
        }
    }
    pub fn push(&mut self, values: [f32; 10]) {
        self.live(values, None);
    }
    pub fn push_scaled(&mut self, values: [f32; 10], gain: f32) {
        let v = self.conditioner.apply(values, &TUNING);
        let level = pipeline::derived_level(&v, &TUNING) * gain;
        self.commit_live(v, level);
    }
    pub fn push_level(&mut self, values: [f32; 10], level: f32) {
        self.live(
            values,
            Some(if level.is_finite() { sat(level) } else { 0. }),
        );
    }
    fn live(&mut self, values: [f32; 10], level: Option<f32>) {
        let v = self.conditioner.apply(values, &TUNING);
        let level = level.unwrap_or_else(|| pipeline::derived_level(&v, &TUNING));
        self.commit_live(v, level);
    }
    fn commit_live(&mut self, v: [f32; 10], level: f32) {
        let level = if level.is_finite() { sat(level) } else { 0. };
        self.held = 0;
        self.last_input = v;
        self.last_level = level;
        self.advance(v, Some(level));
        self.current[SIZE] = self.conditioner.size(v[0], &TUNING);
    }
    pub fn gap(&mut self) {
        self.held = self.held.saturating_add(1);
        let k = pipeline::fade_weight(self.held);
        let mut held = self.last_input;
        held[pipeline::IMPACT..].fill(0.);
        let (v, level) = if k > 0. {
            let lightness = self.palette.lightness(self.tick);
            let ambient = self.ambient.at(self.tick + 1, lightness);
            let level = pipeline::derived_level(&ambient, &TUNING);
            (
                pipeline::blend(held, ambient, k),
                self.last_level + (level - self.last_level) * k,
            )
        } else {
            (held, self.last_level)
        };
        self.conditioner.relax(&TUNING);
        self.advance(v, Some(level));
        self.current[SIZE] = self.conditioner.size(v[0], &TUNING);
    }
    pub fn live_ticks_ago(&self) -> u32 {
        self.held
    }
    pub fn gain(&self) -> f32 {
        self.conditioner.gain
    }
    pub fn set_track(&mut self, seed: u32, energy: f32) {
        if seed != self.ambient.seed {
            self.palette.set(
                palette::fallback(seed),
                self.tick,
                palette::DEFAULT_FADE_TICKS,
            );
        }
        self.ambient = Ambient::new(seed, energy);
    }
    pub fn set_palette(&mut self, colors: palette::Colors, fade_ticks: u32) {
        self.palette.set(colors, self.tick, fade_ticks);
    }
    pub fn set_artwork(&mut self, rgba: &[u8], width: u32, height: u32) -> bool {
        palette::extract(rgba, width, height)
            .map(|c| self.set_palette(c, palette::DEFAULT_FADE_TICKS))
            .is_some()
    }
    pub fn palette(&self) -> palette::Colors {
        self.palette.at(self.tick)
    }
    fn advance(&mut self, values: [f32; 10], level: Option<f32>) {
        let v = values.map(|x| if x.is_finite() { sat(x) } else { 0. });
        self.tick += 1;
        self.prev = self.current;
        self.last_phases = self.phases;
        if v[..6].iter().all(|x| *x < 0.001) && v[7] == 0. && v[8] == 0. {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        if v[7] > 0. {
            let last = self.hits[0];
            let direction = if last.power > 0. && self.tick - last.at <= 85 {
                -last.direction
            } else {
                1.
            };
            self.hits.rotate_right(1);
            self.hits[0] = Hit {
                at: self.tick,
                power: v[7],
                direction,
            };
        }
        if v[8] > 0. {
            self.accents.rotate_right(1);
            self.accents[0] = Hit {
                at: self.tick,
                power: v[8],
                direction: 0.,
            };
        }
        if v[9] > 0. {
            self.section = if self.section > 0. { -v[9] } else { v[9] };
        }
        let active = 1. - ease(self.quiet as f32 / 150.);
        self.last_drive = self.drive;
        let speed = if let Some(level) = level {
            let target = response(level, self.slope);
            let k = if target > self.drive {
                0.079955585
            } else {
                0.030766765
            };
            self.drive += (target - self.drive) * k;
            if (self.drive - target).abs() < 0.00002 {
                self.drive = target;
            }
            self.drive
        } else {
            self.drive = 1.;
            self.last_drive = 1.;
            1.
        };
        let idle = if level.is_some() {
            MIN_DRIVE * (1. - active)
        } else {
            0.
        };
        let targets = [v[0], v[1], v[2], v[3], v[4], v[5], self.section];
        for (i, &target) in targets.iter().enumerate() {
            let rise = [0.067, 0.105, 0.048, 0.35, 0.14, 0.12, 0.70];
            let fall = [0.23, 0.28, 0.18, 0.67, 0.30, 0.29, 0.70];
            let tau = if target > self.prev[i] {
                rise[i]
            } else {
                fall[i]
            };
            self.current[i] += (target - self.prev[i])
                * (1. - (-0.01_f32 / (tau * (0.5 + sat(self.smoothing)))).exp())
                * active;
        }
        for (i, value) in v.iter().take(3).enumerate() {
            self.current[8 + i] += (value - self.prev[8 + i]) * active * 0.009;
        }
        let spectrum =
            3.7 * (v[5] - 0.45) + 2.4 * (v[1] - v[0]) + 2.0 * (0.8 - v[4]) + 0.75 * self.section;
        self.current[11] += (spectrum - self.prev[11]) * active * v[3] * 0.009 * speed;
        self.current[13] += 0.039 * active * (v[7] - 0.84 * v[8] - self.prev[13]);
        self.phases.sway += f64::from(active * self.current[13] * 0.24 * speed);
        self.phases.slow += f64::from(
            0.01 * (idle + speed * active * (0.18 + 0.64 * v[2] + 0.91 * v[6] + 0.32 * v[1])),
        );
        self.phases.flow += f64::from(
            0.01 * (idle
                + speed * active * (0.34 + 0.46 * self.current[1] + 0.32 * self.current[3])),
        );
    }
    pub fn sample(&self, t: f64, aspect: f32) -> [f32; 64] {
        let mut out = [0.; 64];
        let f = (t * 100. - f64::from(self.tick) + 1.).clamp(0., 1.) as f32;
        let p: [f32; 16] =
            std::array::from_fn(|i| self.prev[i] + (self.current[i] - self.prev[i]) * f);
        let phases = Phases::between(self.last_phases, self.phases, f);
        let drive = self.last_drive + (self.drive - self.last_drive) * f;
        out[..4].copy_from_slice(&[aspect, wrapped(phases.flow), drive, 1.]);
        out[4..8].copy_from_slice(&p[..4]);
        out[8..11].copy_from_slice(&p[4..7]);
        out[10] *= drive;
        let mut start = [0.; 2];
        let mut slot = 0;
        for &h in &self.hits {
            let a = age(t, h);
            if a < 0. || a >= 0.80 || h.power == 0. {
                continue;
            }
            let k = if h.direction > 0. { 0 } else { 1 };
            start[k] += attack(a) * h.power;
            let x = sat(a / 0.38);
            let tail = sat((a - 0.38) / 0.42);
            let strength = ease(a / 0.035) * (1. - 0.4 * x) * (1. - ease(tail)) * h.power;
            if slot < HIT_SLOTS {
                let j = 16 + slot * 4;
                out[j..j + 4].copy_from_slice(&[
                    if k == 0 { x } else { 1. - x },
                    strength,
                    h.direction,
                    0.09 + 0.07 * tail,
                ]);
                slot += 1;
            }
            out[14] += strength * (1. - x);
        }
        for h in self.accents {
            let a = age(t, h);
            if (0.0..0.38).contains(&a) {
                out[11] += h.power * ease(a / 0.018) * (1. - ease(a / 0.38)) * (-a * 8.).exp();
            }
        }
        out[12] = start[0].min(1.35);
        out[13] = start[1].min(1.35);
        out[14] = out[14].min(1.4);
        out[15] =
            p[11] + 0.37 * (phases.slow * 0.56).sin() as f32 + 0.65 * phases.sway.sin() as f32;
        for i in 0..3 {
            let x = (p[i] - p[8 + i]) * 3.4;
            out[51 + i * 4] = x / (1. + x.abs());
        }
        out[63] = wrapped(phases.slow + 0.74 * phases.sway);
        out[44] = p[SIZE];
        out[46] = self.look.reflections;
        let colors = self.palette.at(self.tick);
        for (k, j) in [48, 52, 56].into_iter().enumerate() {
            out[j..j + 3].copy_from_slice(&colors[k * 3..k * 3 + 3]);
        }
        let look = self.look;
        out[60..63].copy_from_slice(&[0.5 + 0.5 * look.rays, look.glow, look.clarity]);
        tint(&mut out, look.chroma);
        if look.optics != 1. {
            out[9] = -1. - look.optics;
        }
        out
    }
}

pub fn spill(base: &[f32; 64], place: [f32; 4]) -> [f32; 64] {
    let mut out = *base;
    out[16..20].copy_from_slice(&place.map(|x| if x.is_finite() { x } else { 0. }));
    out[20..44].fill(0.);
    out
}

pub fn tint(u: &mut [f32; 64], amount: f32) {
    if amount <= 0. {
        return;
    }
    let (s, c) = (u[15] * sat(amount)).sin_cos();
    for j in [48, 52, 56] {
        let (r, g, b) = (u[j], u[j + 1], u[j + 2]);
        let m = (r + g + b) * (1. - c) / 3.;
        let k = s * 0.57735026;
        u[j] = sat(c * r + m + k * (b - g));
        u[j + 1] = sat(c * g + m + k * (r - b));
        u[j + 2] = sat(c * b + m + k * (g - r));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_of_uptime_do_not_change_the_motion() {
        let shift = 40_000_000;
        let mut young = Scene::new();
        for tick in 1..=500 {
            young.push(fixture(tick));
        }
        let mut old = young;
        old.tick += shift;
        for h in old.hits.iter_mut().chain(old.accents.iter_mut()) {
            h.at += shift;
        }
        for phases in [&mut old.phases, &mut old.last_phases] {
            phases.flow += 400. * PHASE_PERIOD;
            phases.slow += 400. * PHASE_PERIOD;
        }
        for tick in 501..=900 {
            young.push(fixture(tick));
            old.push(fixture(tick));
            for part in [0.25, 0.5, 0.75, 1.] {
                let at = f64::from(tick - 1) + part;
                let a = young.sample(at * 0.01, 1.);
                let b = old.sample((at + f64::from(shift)) * 0.01, 1.);
                for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                    assert!((x - y).abs() < 1e-4, "tick {tick}+{part}: [{i}] {x} {y}");
                }
            }
        }
    }

    fn rates(source: &str, name: &str) -> Vec<f64> {
        let digit = |c: char| c.is_ascii_digit() || c == '.';
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
        source
            .match_indices(name)
            .filter_map(|(i, _)| {
                let (before, after) = (&source[..i], &source[i + name.len()..]);
                if before.ends_with(word) || after.starts_with(word) {
                    return None;
                }
                let left = before.strip_suffix('*').map(|b| {
                    let start = b.trim_end_matches(digit).len();
                    &b[start..]
                });
                let right = after.strip_prefix('*').map(|a| {
                    let end = a.find(|c| !digit(c)).unwrap_or(a.len());
                    &a[..end]
                });
                left.or(right)?.parse().ok()
            })
            .collect()
    }

    #[test]
    fn shaders_see_no_jump_when_a_phase_wraps() {
        assert_eq!(rates("sin(0.5*t)+t*1.2+cat*3.+t", "t"), [0.5, 1.2]);
        let mut found = 0;
        for source in [
            include_str!("../shaders/tide.wgsl"),
            include_str!("../shaders/ribbon.wgsl"),
            include_str!("../shaders/spill.wgsl"),
        ] {
            for rate in [rates(source, "t"), rates(source, "slow")].concat() {
                let turns = rate * PHASE_PERIOD / std::f64::consts::TAU;
                assert!((turns - turns.round()).abs() < 1e-9, "{rate}");
                found += 1;
            }
        }
        assert!(found > 40, "{found}");
        assert_eq!(wrapped(3. * PHASE_PERIOD + 1.), 1.);
        assert!(wrapped(-1.) > 600.);
    }
}
