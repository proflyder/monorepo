use super::icons::Seg;
use super::layout::{Block, Item, Op, Rgba};
use super::text::Fonts;
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
    Rect, SpreadMode, Stroke, StrokeDash, Transform,
};

pub struct Panel {
    pub base: Pixmap,
    pub pulse: Option<Pixmap>,
    pub origin: (f32, f32),
    pub period: Option<f32>,
}

impl Panel {
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.base.width(), self.base.height())
    }
}

fn color(c: Rgba, alpha: f32) -> Color {
    Color::from_rgba(
        c.r.clamp(0., 1.),
        c.g.clamp(0., 1.),
        c.b.clamp(0., 1.),
        (c.a * alpha).clamp(0., 1.),
    )
    .unwrap_or(Color::TRANSPARENT)
}

fn solid(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c, 1.));
    p.anti_alias = true;
    p
}

struct Canvas<'a> {
    pix: &'a mut Pixmap,
    scale: f32,
    margin: f32,
}

impl Canvas<'_> {
    fn tx(&self) -> Transform {
        Transform::from_row(self.scale, 0., 0., self.scale, self.margin, self.margin)
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
        Rect::from_xywh(x, y, w.max(0.01), h.max(0.01))
    }

    fn op(&mut self, op: &Op, tint: Option<Rgba>, fonts: &mut Fonts) {
        let pick = |c: Rgba| tint.map_or(c, |t| t.alpha(t.a));
        match op {
            Op::Fill { rect, top, bottom } => {
                let Some(r) = self.rect(rect.x, rect.y, rect.w, rect.h) else {
                    return;
                };
                let mut paint = solid(pick(*top));
                if tint.is_none()
                    && top != bottom
                    && let Some(shader) = LinearGradient::new(
                        Point::from_xy(0., rect.y),
                        Point::from_xy(0., rect.y + rect.h),
                        vec![
                            GradientStop::new(0., color(*top, 1.)),
                            GradientStop::new(1., color(*bottom, 1.)),
                        ],
                        SpreadMode::Pad,
                        Transform::identity(),
                    )
                {
                    paint.shader = shader;
                }
                self.pix.fill_rect(r, &paint, self.tx(), None);
            }
            Op::Border {
                rect,
                color: c,
                dashed,
            } => {
                let px = 1. / self.scale;
                let Some(r) =
                    self.rect(rect.x + px / 2., rect.y + px / 2., rect.w - px, rect.h - px)
                else {
                    return;
                };
                let path = PathBuilder::from_rect(r);
                let mut stroke = Stroke {
                    width: 1.,
                    ..Stroke::default()
                };
                if *dashed {
                    stroke.dash = StrokeDash::new(vec![3., 3.], 0.);
                }
                self.pix
                    .stroke_path(&path, &solid(pick(*c)), &stroke, self.tx(), None);
            }
            Op::InsetGlow {
                rect,
                color: c,
                radius,
            } => {
                let c = pick(*c);
                let edges = [
                    (
                        (rect.x, rect.y),
                        (rect.x, rect.y + radius),
                        (rect.x, rect.y, rect.w, *radius),
                    ),
                    (
                        (rect.x, rect.y + rect.h),
                        (rect.x, rect.y + rect.h - radius),
                        (rect.x, rect.y + rect.h - radius, rect.w, *radius),
                    ),
                    (
                        (rect.x, rect.y),
                        (rect.x + radius, rect.y),
                        (rect.x, rect.y, *radius, rect.h),
                    ),
                    (
                        (rect.x + rect.w, rect.y),
                        (rect.x + rect.w - radius, rect.y),
                        (rect.x + rect.w - radius, rect.y, *radius, rect.h),
                    ),
                ];
                for (a, b, (x, y, w, h)) in edges {
                    let Some(shader) = LinearGradient::new(
                        Point::from_xy(a.0, a.1),
                        Point::from_xy(b.0, b.1),
                        vec![
                            GradientStop::new(0., color(c, 1.)),
                            GradientStop::new(1., color(c, 0.)),
                        ],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) else {
                        continue;
                    };
                    let mut paint = Paint {
                        shader,
                        ..Paint::default()
                    };
                    paint.anti_alias = true;
                    if let Some(r) = self.rect(x, y, w, h) {
                        self.pix.fill_rect(r, &paint, self.tx(), None);
                    }
                }
            }
            Op::Line {
                a,
                b,
                width,
                color: c,
            } => {
                let mut pb = PathBuilder::new();
                pb.move_to(a.0, a.1);
                pb.line_to(b.0, b.1);
                if let Some(path) = pb.finish() {
                    let stroke = Stroke {
                        width: *width,
                        ..Stroke::default()
                    };
                    self.pix
                        .stroke_path(&path, &solid(pick(*c)), &stroke, self.tx(), None);
                }
            }
            Op::Disc { c, r, color: col } => {
                if let Some(path) = PathBuilder::from_circle(c.0, c.1, *r) {
                    self.pix.fill_path(
                        &path,
                        &solid(pick(*col)),
                        FillRule::Winding,
                        self.tx(),
                        None,
                    );
                }
            }
            Op::Path {
                segs,
                width,
                color: c,
                fill,
            } => {
                let mut pb = PathBuilder::new();
                for s in segs {
                    match *s {
                        Seg::Move(x, y) => pb.move_to(x, y),
                        Seg::Line(x, y) => pb.line_to(x, y),
                        Seg::Cubic(a, b, c2, d, x, y) => pb.cubic_to(a, b, c2, d, x, y),
                        Seg::Close => pb.close(),
                    }
                }
                let Some(path) = pb.finish() else {
                    return;
                };
                if *fill {
                    self.pix
                        .fill_path(&path, &solid(pick(*c)), FillRule::Winding, self.tx(), None);
                } else {
                    let stroke = Stroke {
                        width: *width,
                        line_cap: tiny_skia::LineCap::Round,
                        line_join: tiny_skia::LineJoin::Round,
                        ..Stroke::default()
                    };
                    self.pix
                        .stroke_path(&path, &solid(pick(*c)), &stroke, self.tx(), None);
                }
            }
            Op::Text {
                x,
                y,
                text,
                style,
                color: c,
            } => {
                let c = pick(*c);
                let ox = (x * self.scale + self.margin).round() as i32;
                let oy = (y * self.scale + self.margin).round() as i32;
                let (w, h) = (self.pix.width() as i32, self.pix.height() as i32);
                let data = self.pix.pixels_mut();
                fonts.draw(text, style, self.scale, |gx, gy, a| {
                    let (px, py) = (ox + gx, oy + gy);
                    if px < 0 || py < 0 || px >= w || py >= h {
                        return;
                    }
                    let k = f32::from(a) / 255. * c.a;
                    let i = (py * w + px) as usize;
                    let d = data[i];
                    let inv = 1. - k;
                    let mix = |s: f32, dst: u8| {
                        (s * k * 255. + f32::from(dst) * inv)
                            .round()
                            .clamp(0., 255.) as u8
                    };
                    let out = tiny_skia::PremultipliedColorU8::from_rgba(
                        mix(c.r, d.red()),
                        mix(c.g, d.green()),
                        mix(c.b, d.blue()),
                        mix(1., d.alpha()),
                    );
                    if let Some(out) = out {
                        data[i] = out;
                    }
                });
            }
        }
    }
}

fn blur(pix: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let (w, h) = (pix.width() as usize, pix.height() as usize);
    let boxes = {
        let ideal = (12. * sigma * sigma / 3. + 1.).sqrt();
        let mut wl = ideal.floor() as usize;
        if wl.is_multiple_of(2) {
            wl -= 1;
        }
        let wu = wl + 2;
        let m = ((12. * sigma * sigma - 3. * (wl * wl) as f32 - 12. * wl as f32 - 9.)
            / (-4. * wl as f32 - 4.))
            .round() as usize;
        [0, 1, 2].map(|i| if i < m { wl } else { wu })
    };
    let mut a: Vec<[f32; 4]> = pix
        .pixels()
        .iter()
        .map(|p| {
            [
                f32::from(p.red()),
                f32::from(p.green()),
                f32::from(p.blue()),
                f32::from(p.alpha()),
            ]
        })
        .collect();
    let mut b = a.clone();
    for size in boxes {
        let r = (size - 1) / 2;
        box_pass(&a, &mut b, w, h, r, true);
        box_pass(&b, &mut a, w, h, r, false);
    }
    for (p, v) in pix.pixels_mut().iter_mut().zip(&a) {
        let q = v.map(|x| x.round().clamp(0., 255.) as u8);
        let alpha = q[3];
        if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(
            q[0].min(alpha),
            q[1].min(alpha),
            q[2].min(alpha),
            alpha,
        ) {
            *p = c;
        }
    }
}

fn box_pass(
    src: &[[f32; 4]],
    dst: &mut [[f32; 4]],
    w: usize,
    h: usize,
    r: usize,
    horizontal: bool,
) {
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let at = |o: usize, i: usize| if horizontal { o * w + i } else { i * w + o };
    let norm = 1. / (2 * r + 1) as f32;
    for o in 0..outer {
        let mut acc = [0f32; 4];
        for i in 0..=r.min(inner.saturating_sub(1)) {
            let v = src[at(o, i)];
            for c in 0..4 {
                acc[c] += v[c];
            }
        }
        for i in 0..inner {
            for c in 0..4 {
                dst[at(o, i)][c] = acc[c] * norm;
            }
            if i + r + 1 < inner {
                let v = src[at(o, i + r + 1)];
                for c in 0..4 {
                    acc[c] += v[c];
                }
            }
            if i >= r {
                let v = src[at(o, i - r)];
                for c in 0..4 {
                    acc[c] -= v[c];
                }
            }
        }
    }
}

fn layer(
    items: &[&Item],
    w: u32,
    h: u32,
    scale: f32,
    margin: f32,
    fonts: &mut Fonts,
) -> Option<Pixmap> {
    let mut main = Pixmap::new(w, h)?;
    let mut radii: Vec<f32> = items
        .iter()
        .flat_map(|i| i.glows.iter().map(|g| g.radius))
        .collect();
    radii.sort_by(|a, b| b.total_cmp(a));
    radii.dedup();
    for radius in radii {
        let mut glow = Pixmap::new(w, h)?;
        {
            let mut canvas = Canvas {
                pix: &mut glow,
                scale,
                margin,
            };
            for item in items {
                for g in item
                    .glows
                    .iter()
                    .filter(|g| (g.radius - radius).abs() < f32::EPSILON)
                {
                    canvas.op(&item.op, Some(g.color), fonts);
                }
            }
        }
        blur(&mut glow, radius * scale / 2.);
        main.draw_pixmap(
            0,
            0,
            glow.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let mut canvas = Canvas {
        pix: &mut main,
        scale,
        margin,
    };
    for item in items {
        canvas.op(&item.op, None, fonts);
    }
    Some(main)
}

fn fade(pix: &mut Pixmap) {
    for p in pix.pixels_mut() {
        let (r, g, b, a) = (
            f32::from(p.red()),
            f32::from(p.green()),
            f32::from(p.blue()),
            p.alpha(),
        );
        let s = 0.35;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let mix = |c: f32| ((luma + (c - luma) * s) * 0.5).round().clamp(0., 255.) as u8;
        let alpha = (f32::from(a) * 0.5).round() as u8;
        if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(
            mix(r).min(alpha),
            mix(g).min(alpha),
            mix(b).min(alpha),
            alpha,
        ) {
            *p = c;
        }
    }
}

#[must_use]
pub fn paint(block: &Block, scale: f32, fonts: &mut Fonts) -> Option<Panel> {
    let reach = block
        .items
        .iter()
        .flat_map(|i| i.glows.iter().map(|g| g.radius))
        .fold(0., f32::max);
    let margin = (reach * scale * 1.2 + 2. * scale).ceil();
    let w = (block.w * scale + 2. * margin).ceil().max(1.) as u32;
    let h = (block.h * scale + 2. * margin).ceil().max(1.) as u32;
    let base: Vec<&Item> = block.items.iter().filter(|i| !i.pulse).collect();
    let pulsing: Vec<&Item> = block.items.iter().filter(|i| i.pulse).collect();
    let mut base = layer(&base, w, h, scale, margin, fonts)?;
    let mut pulse = if pulsing.is_empty() || block.pulse.is_none() {
        None
    } else {
        layer(&pulsing, w, h, scale, margin, fonts)
    };
    if block.faded {
        fade(&mut base);
        if let Some(p) = pulse.as_mut() {
            fade(p);
        }
    }
    Some(Panel {
        base,
        pulse,
        origin: (margin, margin),
        period: block.pulse,
    })
}

#[must_use]
pub fn pulse_alpha(period: f32, t: f32) -> f32 {
    let phase = (t / period).rem_euclid(1.);
    let x = if phase < 0.5 {
        phase * 2.
    } else {
        2. - phase * 2.
    };
    let eased = x * x * (3. - 2. * x);
    1. - 0.65 * eased
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_matches_css_keyframes() {
        assert!((pulse_alpha(1.1, 0.) - 1.).abs() < 1e-6);
        assert!((pulse_alpha(1.1, 0.55) - 0.35).abs() < 1e-6);
        assert!((pulse_alpha(1.8, 1.8) - 1.).abs() < 1e-4);
    }

    #[test]
    fn blur_spreads_energy() {
        let mut p = Pixmap::new(41, 41).unwrap();
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE);
        p.fill_rect(
            Rect::from_xywh(20., 20., 1., 1.).unwrap(),
            &paint,
            Transform::identity(),
            None,
        );
        blur(&mut p, 3.);
        let center = p.pixel(20, 20).unwrap().alpha();
        let side = p.pixel(23, 20).unwrap().alpha();
        assert!(center < 255 && side > 0 && side <= center);
    }
}
