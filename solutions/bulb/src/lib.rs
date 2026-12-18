pub mod audio;
#[cfg(not(target_arch = "wasm32"))]
mod ffi;
mod study;
pub use study::{fixture, study};
#[cfg(target_arch = "wasm32")]
mod wasm;

#[derive(Clone, Copy, Default)]
struct Hit {
    at: u32,
    power: f32,
    direction: f32,
}
#[derive(Clone, Copy)]
pub struct Scene {
    tick: u32,
    current: [f32; 15],
    prev: [f32; 15],
    hits: [Hit; 9],
    accents: [Hit; 6],
    quiet: u32,
    drive: f32,
    last_drive: f32,
    section: f32,
    pub smoothing: f32,
    pub slope: f32,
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
fn age(t: f32, h: Hit) -> f32 {
    t - h.at as f32 * 0.01
}
pub fn attack(t: f32) -> f32 {
    let x = (t / 0.06).max(0.);
    x * (1. - x).exp()
}
impl Scene {
    pub fn new() -> Self {
        Self {
            tick: 0,
            current: [0.; 15],
            prev: [0.; 15],
            hits: [Hit::default(); 9],
            accents: [Hit::default(); 6],
            quiet: 150,
            drive: MIN_DRIVE,
            last_drive: MIN_DRIVE,
            section: 0.,
            smoothing: 0.5,
            slope: DEFAULT_SLOPE,
        }
    }
    pub fn push(&mut self, values: [f32; 10]) {
        self.push_level(values, values[3]);
    }
    pub fn push_level(&mut self, values: [f32; 10], level: f32) {
        self.advance(
            values,
            Some(if level.is_finite() { sat(level) } else { 0. }),
        );
    }
    fn advance(&mut self, values: [f32; 10], level: Option<f32>) {
        let v = values.map(|x| if x.is_finite() { sat(x) } else { 0. });
        self.tick += 1;
        self.prev = self.current;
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
        self.current[14] += active * self.current[13] * 0.24 * speed;
        self.current[12] +=
            0.01 * (idle + speed * active * (0.18 + 0.64 * v[2] + 0.91 * v[6] + 0.32 * v[1]));
        self.current[7] += 0.01
            * (idle + speed * active * (0.34 + 0.46 * self.current[1] + 0.32 * self.current[3]));
    }
    pub fn sample(&self, t: f32, aspect: f32) -> [f32; 64] {
        let mut out = [0.; 64];
        let f = sat(t * 100. - self.tick as f32 + 1.);
        let p: [f32; 15] =
            std::array::from_fn(|i| self.prev[i] + (self.current[i] - self.prev[i]) * f);
        let drive = self.last_drive + (self.drive - self.last_drive) * f;
        out[..4].copy_from_slice(&[aspect, p[7], drive, 1.]);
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
            if slot < 8 {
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
        out[15] = p[11] + 0.37 * (p[12] * 0.56).sin() + 0.65 * p[14].sin();
        for i in 0..3 {
            let x = (p[i] - p[8 + i]) * 3.4;
            out[51 + i * 4] = x / (1. + x.abs());
        }
        out[63] = p[12] + 0.74 * p[14];
        out[48..51].copy_from_slice(&[0.19, 0.96, 0.84]);
        out[52..55].copy_from_slice(&[1., 0.27, 0.16]);
        out[56..59].copy_from_slice(&[0.36, 0.19, 1.]);
        out[60..63].copy_from_slice(&[1., 1., 0.45]);
        tint(&mut out, 1.);
        out
    }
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
