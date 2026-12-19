use crate::config::Corner;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub dpr: f32,
}

impl Viewport {
    #[must_use]
    pub fn css(&self) -> (f32, f32) {
        (self.width as f32 / self.dpr, self.height as f32 / self.dpr)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Px {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub orb: Px,
    pub spill: [f32; 4],
    pub wave: Px,
    pub gap: f32,
}

#[must_use]
pub fn layout(v: Viewport) -> Layout {
    let (w, h) = v.css();
    let size = (0.66 * h).min(0.56 * w);
    let (cx, cy) = (0.5 * w, 0.37 * h);
    let orb = Px {
        x: (cx - size / 2.) * v.dpr,
        y: (cy - size / 2.) * v.dpr,
        w: size * v.dpr,
        h: size * v.dpr,
    };
    let spill = [
        cx / w * 2. - 1.,
        1. - cy / h * 2.,
        size * 0.337 / h * 2.,
        w / h,
    ];
    let ww = (0.78 * w).clamp(320., 1120.);
    let wh = (0.14 * h).min(132.);
    let wave = Px {
        x: (0.5 * w - ww / 2.) * v.dpr,
        y: 0.82 * h * v.dpr,
        w: ww * v.dpr,
        h: wh * v.dpr,
    };
    let gap = (0.031 * w).clamp(24., 72.) * v.dpr;
    Layout {
        orb,
        spill,
        wave,
        gap,
    }
}

#[must_use]
pub fn place(corner: Corner, v: Viewport, gap: f32, size: (f32, f32)) -> (f32, f32) {
    let x = if corner.right() {
        v.width as f32 - gap - size.0
    } else {
        gap
    };
    let y = if corner.bottom() {
        v.height as f32 - gap - size.1
    } else {
        gap
    };
    (x, y)
}

#[must_use]
pub fn breathe(t: f64) -> (f32, f32) {
    let p = (t / 11.).rem_euclid(2.);
    let x = if p < 1. { p } else { 2. - p } as f32;
    let e = ease_in_out(x);
    (0.82 + 0.18 * e, 0.985 + 0.035 * e)
}

fn ease_in_out(x: f32) -> f32 {
    let (mut lo, mut hi) = (0f32, 1f32);
    let bez = |t: f32, a: f32, b: f32| {
        3. * (1. - t) * (1. - t) * t * a + 3. * (1. - t) * t * t * b + t * t * t
    };
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        if bez(mid, 0.42, 0.58) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez((lo + hi) / 2., 0., 1.)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StageUniform {
    pub size: [f32; 2],
    pub opacity: f32,
    pub scale: f32,
    pub black: f32,
    pub pad: [f32; 3],
}

#[must_use]
pub fn stage_uniform(v: Viewport, t: f64, black: bool) -> StageUniform {
    let (opacity, scale) = breathe(t);
    StageUniform {
        size: [v.width as f32, v.height as f32],
        opacity,
        scale,
        black: if black { 1. } else { 0. },
        pad: [0.; 3],
    }
}

pub const MAX_BARS: usize = 160;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WaveUniform {
    pub rect: [f32; 4],
    pub c0: [f32; 4],
    pub c1: [f32; 4],
    pub c2: [f32; 4],
    pub params: [f32; 4],
    pub progress: [f32; 4],
    pub halves: [[f32; 4]; MAX_BARS / 4],
}

#[must_use]
pub fn bar_count(span: f32, live: bool) -> usize {
    if live {
        ((span / 6.2).round() as usize).clamp(64, MAX_BARS)
    } else {
        ((span / 5.4).round() as usize).clamp(90, MAX_BARS)
    }
}

#[must_use]
pub fn wave_uniform(
    rect: Px,
    dpr: f32,
    bands: &[f32; 64],
    palette: [f32; 9],
    progress: Option<f32>,
) -> WaveUniform {
    let width = rect.w / dpr;
    let height = rect.h / dpr;
    let span = width - 6.;
    let bars = bar_count(span, true);
    let max_half = height * 0.62 * 0.48;
    let mut halves = [[0f32; 4]; MAX_BARS / 4];
    for i in 0..bars {
        let s = (i as f32 / (bars - 1) as f32 * 2. - 1.).abs();
        let position = i as f32 / (bars - 1) as f32 * 63.;
        let low = position.floor() as usize;
        let mix = position - low as f32;
        let band = bands[low] * (1. - mix) + bands[(low + 1).min(63)] * mix;
        let half =
            (max_half * (1. - s * s).max(0.).powf(1.05) * (band.max(0.).powf(0.56) * 1.5).min(1.))
                .max(0.4);
        halves[i / 4][i % 4] = half;
    }
    let c = |k: usize| [palette[k * 3], palette[k * 3 + 1], palette[k * 3 + 2], 1.];
    WaveUniform {
        rect: [rect.x, rect.y, rect.w, rect.h],
        c0: c(0),
        c1: c(1),
        c2: c(2),
        params: [dpr, bars as f32, (span / 440.).clamp(1.6, 2.4), 0.97],
        progress: [
            progress.map_or(-1., |p| p.clamp(0., 1.)),
            (span / 390.).clamp(2., 2.9),
            0.,
            0.,
        ],
        halves,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PanelUniform {
    pub rect: [f32; 4],
    pub size: [f32; 2],
    pub opacity: f32,
    pub pulse: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orb_and_wave_follow_css() {
        let v = Viewport {
            width: 2560,
            height: 1440,
            dpr: 1.,
        };
        let l = layout(v);
        assert!((l.orb.w - 950.4).abs() < 0.01);
        assert!((l.orb.x - (1280. - 475.2)).abs() < 0.01);
        assert!((l.orb.y - (532.8 - 475.2)).abs() < 0.01);
        assert!((l.wave.w - 1120.).abs() < 0.01);
        assert!((l.wave.h - 132.).abs() < 0.01);
        assert!((l.spill[2] - 950.4 * 0.337 / 1440. * 2.).abs() < 1e-5);
        assert!((l.gap - 72.).abs() < 0.01);
        let narrow = layout(Viewport {
            width: 1000,
            height: 2000,
            dpr: 2.,
        });
        assert!((narrow.orb.w - 0.56 * 500. * 2.).abs() < 0.01);
    }

    #[test]
    fn corners_and_breathing() {
        let v = Viewport {
            width: 1920,
            height: 1080,
            dpr: 1.,
        };
        assert_eq!(place(Corner::Tr, v, 60., (400., 300.)), (1460., 60.));
        assert_eq!(place(Corner::Bl, v, 60., (400., 300.)), (60., 720.));
        let (o0, s0) = breathe(0.);
        let (o1, s1) = breathe(11.);
        assert!((o0 - 0.82).abs() < 1e-4 && (s0 - 0.985).abs() < 1e-4);
        assert!((o1 - 1.).abs() < 1e-4 && (s1 - 1.02).abs() < 1e-4);
        assert!((breathe(5.5).0 - 0.91).abs() < 0.01);
    }

    #[test]
    fn idle_wave_is_a_row_of_dots() {
        let rect = Px {
            x: 0.,
            y: 0.,
            w: 1120.,
            h: 132.,
        };
        let u = wave_uniform(rect, 1., &[0.; 64], [0.5; 9], None);
        assert_eq!(u.params[1] as usize, 160);
        assert!((u.halves[0][0] - 0.4).abs() < 1e-6);
        let mut loud = [0.; 64];
        loud[32] = 1.;
        let u = wave_uniform(rect, 1., &loud, [0.5; 9], None);
        assert!(u.halves[20][0] > 1.);
        assert_eq!(bar_count(500., false), 93);
        assert!((u.progress[0] + 1.).abs() < 1e-6);
        let u = wave_uniform(rect, 1., &loud, [0.5; 9], Some(1.7));
        assert!((u.progress[0] - 1.).abs() < 1e-6);
        assert!((u.progress[1] - 1114. / 390.).abs() < 1e-4);
    }
}
