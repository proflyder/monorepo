pub type Colors = [f32; 9];

pub const DEFAULT_FADE_TICKS: u32 = 150;

pub const PALETTES: [(&str, Colors); 8] = [
    ("dusk", [0.19, 0.96, 0.84, 1., 0.27, 0.16, 0.36, 0.19, 1.]),
    (
        "frost",
        [0.741, 0.918, 1., 0.733, 0.329, 1., 0.388, 0.208, 0.933],
    ),
    (
        "amber",
        [1., 0.894, 0.627, 1., 0.439, 0.196, 0.733, 0.157, 0.451],
    ),
    (
        "deep",
        [0.451, 1., 0.871, 0.212, 0.576, 1., 0.208, 0.133, 0.69],
    ),
    ("neon", [0.27, 0.94, 0.9, 0.8, 0.56, 1., 0.41, 0.25, 1.]),
    (
        "aurora",
        [0.49, 1., 0.69, 1., 0.369, 0.812, 0.184, 0.42, 1.],
    ),
    (
        "coral",
        [1., 0.702, 0.541, 1., 0.239, 0.431, 0.416, 0.169, 0.851],
    ),
    (
        "lagoon",
        [0.31, 0.941, 1., 1., 0.831, 0.361, 0.122, 0.247, 0.82],
    ),
];

pub fn fallback(seed: u32) -> Colors {
    PALETTES[(seed % PALETTES.len() as u32) as usize].1
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    from: Colors,
    to: Colors,
    start: u32,
    fade: u32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            from: PALETTES[0].1,
            to: PALETTES[0].1,
            start: 0,
            fade: 0,
        }
    }
}

impl Palette {
    pub fn at(&self, tick: u32) -> Colors {
        if self.fade == 0 {
            return self.to;
        }
        let k = smooth(tick.saturating_sub(self.start) as f32 / self.fade as f32);
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }

    pub fn target(&self) -> Colors {
        self.to
    }

    pub fn set(&mut self, colors: Colors, tick: u32, fade: u32) {
        let colors = colors.map(|c| if c.is_finite() { c.clamp(0., 1.) } else { 0. });
        if colors == self.to {
            return;
        }
        self.from = self.at(tick);
        self.to = colors;
        self.start = tick;
        self.fade = if tick == 0 { 0 } else { fade };
    }

    pub fn lightness(&self, tick: u32) -> f32 {
        self.at(tick).iter().sum::<f32>() / 9.
    }
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = match () {
        _ if d <= 1e-6 => 0.,
        _ if max == r => ((g - b) / d).rem_euclid(6.),
        _ if max == g => (b - r) / d + 2.,
        _ => (r - g) / d + 4.,
    };
    let s = if max > 0. { d / max } else { 0. };
    (h / 6., s, max)
}

fn rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.) * 6.;
    let c = v * s;
    let x = c * (1. - (h % 2. - 1.).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    [r + m, g + m, b + m]
}

const BINS: usize = 24;
const MIN_SPACING: usize = 3;
const MIN_COLOURFULNESS: f32 = 0.06;
const MAX_SAMPLES: usize = 4096;

pub fn extract(rgba: &[u8], width: u32, height: u32) -> Option<Colors> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels == 0 || rgba.len() < pixels * 4 {
        return None;
    }
    let step = pixels.div_ceil(MAX_SAMPLES).max(1);
    let mut weight = [0f32; BINS];
    let mut hue = [0f32; BINS];
    let mut sum = 0.;
    let mut seen = 0.;
    for px in rgba[..pixels * 4].as_chunks::<4>().0.iter().step_by(step) {
        if px[3] < 128 {
            continue;
        }
        let (h, s, v) = hsv(
            f32::from(px[0]) / 255.,
            f32::from(px[1]) / 255.,
            f32::from(px[2]) / 255.,
        );
        seen += 1.;
        let w = s * s * v * f32::from(u8::from(v > 0.12));
        let bin = ((h * BINS as f32) as usize).min(BINS - 1);
        weight[bin] += w;
        hue[bin] += w * h;
        sum += w;
    }
    if seen == 0. || sum / seen < MIN_COLOURFULNESS {
        return None;
    }
    let mut order: Vec<usize> = (0..BINS).filter(|&i| weight[i] > 0.).collect();
    order.sort_by(|a, b| weight[*b].total_cmp(&weight[*a]).then(a.cmp(b)));
    let mut picked: Vec<usize> = Vec::with_capacity(3);
    for bin in order {
        let far = picked.iter().all(|&p| {
            let d = p.abs_diff(bin);
            d.min(BINS - d) >= MIN_SPACING
        });
        if far && weight[bin] >= sum * 0.04 {
            picked.push(bin);
        }
        if picked.len() == 3 {
            break;
        }
    }
    let hues: Vec<f32> = picked.iter().map(|&b| hue[b] / weight[b]).collect();
    let first = hues[0];
    let second = hues.get(1).copied().unwrap_or(first + 0.11);
    let third = hues.get(2).copied().unwrap_or(first - 0.17);
    let mut out = [0.; 9];
    out[..3].copy_from_slice(&rgb(first, 0.72, 0.98));
    out[3..6].copy_from_slice(&rgb(second, 0.78, 1.));
    out[6..].copy_from_slice(&rgb(third, 0.82, 0.92));
    Some(out)
}
