use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

impl Seg {
    #[must_use]
    pub fn map(self, f: impl Fn(f32, f32) -> (f32, f32)) -> Self {
        match self {
            Self::Move(x, y) => {
                let (x, y) = f(x, y);
                Self::Move(x, y)
            }
            Self::Line(x, y) => {
                let (x, y) = f(x, y);
                Self::Line(x, y)
            }
            Self::Cubic(a, b, c, d, x, y) => {
                let (a, b) = f(a, b);
                let (c, d) = f(c, d);
                let (x, y) = f(x, y);
                Self::Cubic(a, b, c, d, x, y)
            }
            Self::Close => Self::Close,
        }
    }
}

pub type Shape = Vec<Seg>;

struct Pen {
    segs: Shape,
    x: f32,
    y: f32,
    start: (f32, f32),
}

impl Pen {
    const fn new() -> Self {
        Self {
            segs: Vec::new(),
            x: 0.,
            y: 0.,
            start: (0., 0.),
        }
    }

    fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.segs.push(Seg::Move(x, y));
        (self.x, self.y, self.start) = (x, y, (x, y));
        self
    }

    fn line(&mut self, dx: f32, dy: f32) -> &mut Self {
        self.x += dx;
        self.y += dy;
        self.segs.push(Seg::Line(self.x, self.y));
        self
    }

    fn arc(&mut self, r: f32, large: bool, sweep: bool, dx: f32, dy: f32) -> &mut Self {
        let (x0, y0) = (self.x, self.y);
        let (x1, y1) = (x0 + dx, y0 + dy);
        arc_to(&mut self.segs, (x0, y0), r, r, large, sweep, (x1, y1));
        (self.x, self.y) = (x1, y1);
        self
    }

    fn close(&mut self) -> &mut Self {
        self.segs.push(Seg::Close);
        (self.x, self.y) = self.start;
        self
    }

    fn take(&mut self) -> Shape {
        std::mem::take(&mut self.segs)
    }
}

fn arc_to(
    out: &mut Shape,
    p0: (f32, f32),
    rx: f32,
    ry: f32,
    large: bool,
    sweep: bool,
    p1: (f32, f32),
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0. || ry == 0. || p0 == p1 {
        out.push(Seg::Line(p1.0, p1.1));
        return;
    }
    let dx2 = (p0.0 - p1.0) / 2.;
    let dy2 = (p0.1 - p1.1) / 2.;
    let lambda = (dx2 * dx2) / (rx * rx) + (dy2 * dy2) / (ry * ry);
    if lambda > 1. {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * dy2 * dy2 - ry * ry * dx2 * dx2).max(0.);
    let den = rx * rx * dy2 * dy2 + ry * ry * dx2 * dx2;
    let mut coef = (num / den).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * dy2 / ry;
    let cyp = -coef * ry * dx2 / rx;
    let cx = cxp + (p0.0 + p1.0) / 2.;
    let cy = cyp + (p0.1 + p1.1) / 2.;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| {
        let a = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        if a.is_finite() { a } else { 0. }
    };
    let ux = (dx2 - cxp) / rx;
    let uy = (dy2 - cyp) / ry;
    let vx = (-dx2 - cxp) / rx;
    let vy = (-dy2 - cyp) / ry;
    let start = angle(1., 0., ux, uy);
    let mut delta = angle(ux, uy, vx, vy);
    if !sweep && delta > 0. {
        delta -= TAU;
    } else if sweep && delta < 0. {
        delta += TAU;
    }
    let parts = (delta.abs() / FRAC_PI_2).ceil().max(1.) as usize;
    let step = delta / parts as f32;
    let k = 4. / 3. * (step / 4.).tan();
    let mut a = start;
    for _ in 0..parts {
        let (s0, c0) = a.sin_cos();
        let (s1, c1) = (a + step).sin_cos();
        out.push(Seg::Cubic(
            cx + rx * (c0 - k * s0),
            cy + ry * (s0 + k * c0),
            cx + rx * (c1 + k * s1),
            cy + ry * (s1 - k * c1),
            cx + rx * c1,
            cy + ry * s1,
        ));
        a += step;
    }
}

#[must_use]
pub fn circle(cx: f32, cy: f32, r: f32) -> Shape {
    let mut out = vec![Seg::Move(cx + r, cy)];
    arc_to(&mut out, (cx + r, cy), r, r, false, true, (cx - r, cy));
    arc_to(&mut out, (cx - r, cy), r, r, false, true, (cx + r, cy));
    out.push(Seg::Close);
    out
}

fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Shape {
    vec![Seg::Move(x1, y1), Seg::Line(x2, y2)]
}

fn cloud(out: &mut Vec<Shape>, x: f32, y: f32, s: f32) {
    let mut p = Pen::new();
    p.move_to(x - 9. * s, y + 5. * s)
        .line(18. * s, 0.)
        .arc(5. * s, false, false, 0., -10. * s)
        .arc(7. * s, false, false, -13. * s, -2. * s)
        .arc(5. * s, false, false, -5. * s, 12. * s)
        .close();
    out.push(p.take());
}

fn sky(out: &mut Vec<Shape>, day: bool, x: f32, y: f32, r: f32) {
    if day {
        out.push(circle(x, y, r));
        for i in 0..8 {
            let a = i as f32 * PI / 4.;
            let (s, c) = a.sin_cos();
            out.push(line(
                x + c * (r + 3.),
                y + s * (r + 3.),
                x + c * (r + 6.),
                y + s * (r + 6.),
            ));
        }
    } else {
        let mut p = Pen::new();
        p.move_to(x + r * 0.3, y - r)
            .arc(r, true, false, r * 0.9, r * 1.5)
            .arc(r * 0.8, false, true, -r * 0.9, -r * 1.5)
            .close();
        out.push(p.take());
    }
}

#[must_use]
pub fn icon(condition: &str, day: bool) -> Vec<Shape> {
    let mut out = Vec::new();
    match condition {
        "clear" => sky(&mut out, day, 24., 24., 8.),
        "partly" => {
            sky(&mut out, day, 17., 17., 6.);
            cloud(&mut out, 27., 27., 1.05);
        }
        "cloudy" => cloud(&mut out, 24., 24., 1.2),
        _ => cloud(&mut out, 24., 20., 1.2),
    }
    match condition {
        "rain" | "drizzle" => {
            let rain = condition == "rain";
            for i in 0..if rain { 4 } else { 3 } {
                let x = i as f32 * 6.;
                out.push(line(15. + x, 31., 13. + x, if rain { 38. } else { 35. }));
            }
        }
        "snow" => {
            for i in 0..3 {
                let x = i as f32 * 8.;
                out.push(line(16. + x, 33., 16. + x, 38.));
                out.push(line(13.8 + x, 34.5, 18.2 + x, 36.5));
                out.push(line(13.8 + x, 36.5, 18.2 + x, 34.5));
            }
        }
        "storm" => out.push(vec![
            Seg::Move(25., 28.),
            Seg::Line(20., 35.),
            Seg::Line(26., 35.),
            Seg::Line(22., 42.),
        ]),
        "fog" => {
            for i in 0..3 {
                let k = i as f32;
                out.push(line(10. + k * 2., 32. + k * 4., 38. - k * 2., 32. + k * 4.));
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(shape: &Shape) -> (f32, f32) {
        shape
            .iter()
            .rev()
            .find_map(|s| match *s {
                Seg::Line(x, y) | Seg::Cubic(_, _, _, _, x, y) => Some((x, y)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn arcs_land_on_svg_endpoints() {
        let mut out = Vec::new();
        cloud(&mut out, 24., 24., 1.);
        let segs = &out[0];
        let cubic_ends: Vec<_> = segs
            .iter()
            .filter_map(|s| match *s {
                Seg::Cubic(_, _, _, _, x, y) => Some((x, y)),
                _ => None,
            })
            .collect();
        assert!(
            cubic_ends
                .iter()
                .any(|&(x, y)| (x - 33.).abs() < 1e-3 && (y - 19.).abs() < 1e-3)
        );
        assert!(
            cubic_ends
                .iter()
                .any(|&(x, y)| (x - 20.).abs() < 1e-3 && (y - 17.).abs() < 1e-3)
        );
        assert_eq!(*segs.last().unwrap(), Seg::Close);
        let c = circle(10., 10., 5.);
        let (x, y) = end(&c);
        assert!((x - 15.).abs() < 1e-3 && (y - 10.).abs() < 1e-3);
    }

    #[test]
    fn every_condition_draws_something() {
        for c in [
            "clear", "partly", "cloudy", "rain", "drizzle", "snow", "storm", "fog", "x",
        ] {
            assert!(!icon(c, true).is_empty(), "{c}");
            assert!(!icon(c, false).is_empty(), "{c}");
        }
        assert_eq!(icon("rain", true).len(), 5);
        assert_eq!(icon("clear", true).len(), 9);
    }
}
