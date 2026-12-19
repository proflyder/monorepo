use super::format::{Body, HudView, Level, WeatherView};
use super::icons::{self, Seg};

pub const ELLIPSIS: &str = "\u{2026}";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.,
            g: g as f32 / 255.,
            b: b as f32 / 255.,
            a,
        }
    }

    #[must_use]
    pub const fn tint(t: [f32; 3], a: f32) -> Self {
        Self {
            r: t[0],
            g: t[1],
            b: t[2],
            a,
        }
    }

    #[must_use]
    pub const fn alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Mono,
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub face: Face,
    pub size: f32,
    pub line: f32,
    pub weight: u16,
    pub spacing: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub color: Rgba,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Fill {
        rect: Rect,
        top: Rgba,
        bottom: Rgba,
    },
    Border {
        rect: Rect,
        color: Rgba,
        dashed: bool,
    },
    InsetGlow {
        rect: Rect,
        color: Rgba,
        radius: f32,
    },
    Line {
        a: (f32, f32),
        b: (f32, f32),
        width: f32,
        color: Rgba,
    },
    Disc {
        c: (f32, f32),
        r: f32,
        color: Rgba,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        style: TextStyle,
        color: Rgba,
    },
    Path {
        segs: Vec<Seg>,
        width: f32,
        color: Rgba,
        fill: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub op: Op,
    pub glows: Vec<Glow>,
    pub pulse: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub w: f32,
    pub h: f32,
    pub items: Vec<Item>,
    pub pulse: Option<f32>,
    pub faded: bool,
}

impl Block {
    fn push(&mut self, op: Op) {
        self.items.push(Item {
            op,
            glows: Vec::new(),
            pulse: false,
        });
    }

    fn glow(&mut self, op: Op, glows: &[Glow]) {
        self.items.push(Item {
            op,
            glows: glows.to_vec(),
            pulse: false,
        });
    }

    fn text(&mut self, x: f32, y: f32, text: &str, style: TextStyle, color: Rgba, glows: &[Glow]) {
        if text.is_empty() {
            return;
        }
        self.glow(
            Op::Text {
                x,
                y,
                text: text.to_owned(),
                style,
                color,
            },
            glows,
        );
    }

    #[must_use]
    pub fn texts(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter_map(|i| match &i.op {
                Op::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

pub trait Measure {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32;
}

pub fn fit(m: &mut dyn Measure, text: &str, style: &TextStyle, max: f32) -> String {
    if m.width(text, style) <= max + 0.01 {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + ELLIPSIS;
        if m.width(&candidate, style) <= max + 0.01 {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let kept: String = chars[..lo].iter().collect();
    if lo == 0 && m.width(ELLIPSIS, style) > max + 0.01 {
        String::new()
    } else {
        kept.trim_end().to_owned() + ELLIPSIS
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub font: f32,
    pub clock: f32,
    pub temp: f32,
    pub gap: f32,
}

impl Metrics {
    #[must_use]
    pub fn for_viewport(width_css: f32) -> Self {
        let vw = width_css / 100.;
        Self {
            font: (0.6 * vw).clamp(11., 16.),
            clock: (5.4 * vw).clamp(64., 150.),
            temp: (2.3 * vw).clamp(30., 64.),
            gap: (3.1 * vw).clamp(24., 72.),
        }
    }
}

const INK: Rgba = Rgba::rgb(226, 216, 255, 0.82);
const BRIGHT: Rgba = Rgba::rgb(244, 238, 255, 0.92);
const VALUE: Rgba = Rgba::rgb(244, 238, 255, 0.88);
const LABEL: Rgba = Rgba::rgb(214, 202, 250, 0.5);
const DIM: Rgba = Rgba::rgb(214, 202, 250, 0.48);
const STAMP: Rgba = Rgba::rgb(214, 202, 250, 0.32);
const OK: Rgba = Rgba::rgb(93, 255, 190, 1.);
const WARN: Rgba = Rgba::rgb(255, 184, 77, 1.);
const CRIT: Rgba = Rgba::rgb(255, 61, 110, 1.);
const WHITE: Rgba = Rgba::rgb(246, 242, 255, 0.96);

fn mono(size: f32, line: f32, spacing: f32) -> TextStyle {
    TextStyle {
        face: Face::Mono,
        size,
        line: size * line,
        weight: 500,
        spacing,
    }
}

fn glow(color: Rgba, radius: f32) -> Glow {
    Glow { color, radius }
}

fn upper(text: &str) -> String {
    text.to_uppercase()
}

struct Hud<'a> {
    m: &'a mut dyn Measure,
    f: f32,
    t: [f32; 3],
    right: bool,
}

impl Hud<'_> {
    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        b: &mut Block,
        (left, right): (f32, f32),
        y: f32,
        text: &str,
        style: TextStyle,
        color: Rgba,
        glows: &[Glow],
    ) {
        let text = fit(self.m, text, &style, right - left);
        let x = if self.right {
            right - self.m.width(&text, &style)
        } else {
            left
        };
        b.text(x, y, &text, style, color, glows);
    }

    fn base(&self) -> TextStyle {
        mono(self.f, 1.55, 0.12)
    }

    fn tag_style(&self) -> TextStyle {
        mono(self.f * 0.86, 1.55, 0.14)
    }

    fn res_style(&self) -> TextStyle {
        mono(self.f * 0.86, 1.55, 0.22)
    }

    fn natural(&mut self, view: &HudView) -> f32 {
        let f = self.f;
        let base = self.base();
        let title = TextStyle {
            weight: 700,
            spacing: 0.28,
            ..base
        };
        let word = TextStyle {
            spacing: 0.2,
            ..base
        };
        let mut widest = self.m.width("\u{25e2}", &base)
            + self.m.width("HOME//GRID", &title)
            + self.m.width(view.status.word(), &word)
            + 0.62 * f
            + 2.1 * f;
        match &view.body {
            Body::Message(text) => widest = widest.max(self.m.width(text, &base)),
            Body::Full {
                issues,
                info,
                stamp,
                ..
            } => {
                for issue in issues {
                    let w = self.m.width(&upper(&issue.text), &base) + 4.4 * f;
                    widest = widest.max(w);
                }
                widest = widest.max(self.m.width(&upper(info), &mono(f, 1.55, 0.1)));
                widest = widest.max(self.m.width(stamp, &mono(f * 0.82, 1.55, 0.2)));
            }
        }
        widest
    }

    fn layout(&mut self, view: &HudView) -> Block {
        let f = self.f;
        let t = self.t;
        let width = (self.natural(view) + 2.2 * f + 2.).clamp(26. * f, 30. * f);
        let left = 1. + 1.1 * f;
        let right = width - 1. - 1.1 * f;
        let inner = right - left;
        let base = self.base();
        let lh = base.line;
        let mut b = Block {
            w: width,
            ..Block::default()
        };
        let mut y = 1. + 0.9 * f;
        let status = view.status;
        let (led, word_color, word_glow) = match status {
            Level::Ok => (Some(OK), OK.alpha(0.8), None),
            Level::Warning => (Some(WARN), WARN, Some(glow(WARN.alpha(0.55), 10.))),
            Level::Critical => (Some(CRIT), CRIT, Some(glow(CRIT.alpha(0.6), 12.))),
            Level::Unknown => (None, INK, None),
            Level::Lost => (None, Rgba::rgb(230, 220, 255, 0.7), None),
        };
        let mark = 0.52 * f;
        let my = y + lh / 2. + 0.36 * f;
        b.glow(
            Op::Path {
                segs: vec![
                    Seg::Move(left + mark, my - mark),
                    Seg::Line(left + mark, my),
                    Seg::Line(left, my),
                    Seg::Close,
                ],
                width: 0.,
                color: Rgba::tint(t, 1.),
                fill: true,
            },
            &[glow(Rgba::tint(t, 0.9), 8.)],
        );
        let mut x = left + self.m.width("\u{25e2}", &base) + 0.7 * f;
        let title = TextStyle {
            weight: 700,
            spacing: 0.28,
            ..base
        };
        b.text(x, y, "HOME//GRID", title, BRIGHT, &[]);
        x += self.m.width("HOME//GRID", &title) + 0.7 * f;
        let r = 0.31 * f;
        let center = (x + r, y + lh / 2.);
        match led {
            Some(color) => {
                b.glow(
                    Op::Disc {
                        c: center,
                        r,
                        color,
                    },
                    &[glow(color.alpha(0.9), 6.), glow(color.alpha(0.45), 14.)],
                );
            }
            None => b.push(Op::Disc {
                c: center,
                r,
                color: Rgba::rgb(200, 190, 230, 0.35),
            }),
        }
        if status.pulses().is_some()
            && let Some(item) = b.items.last_mut()
        {
            item.pulse = true;
        }
        let word_style = TextStyle {
            spacing: 0.2,
            ..base
        };
        let word = status.word();
        let ww = self.m.width(word, &word_style);
        b.text(
            right - ww,
            y,
            word,
            word_style,
            word_color,
            &word_glow.into_iter().collect::<Vec<_>>(),
        );
        y += lh + 0.55 * f;
        b.push(Op::Fill {
            rect: Rect {
                x: left,
                y,
                w: inner,
                h: 1.,
            },
            top: Rgba::tint(t, 0.22),
            bottom: Rgba::tint(t, 0.22),
        });
        y += 1.;
        let mut margin = 0.6 * f;
        match &view.body {
            Body::Message(text) => {
                y += margin;
                self.line(&mut b, (left, right), y, text, mono(f, 1.55, 0.1), DIM, &[]);
                y += lh;
                margin = 0.;
            }
            Body::Full {
                tags,
                resources,
                issues,
                info,
                stamp,
            } => {
                y += margin;
                let ts = self.tag_style();
                let pad_x = 0.45 * ts.size;
                let pad_y = 0.05 * ts.size;
                let th = ts.line + 2. * pad_y + 2.;
                let mut tx = left;
                for (name, level) in tags {
                    let tw = self.m.width(name, &ts) + 2. * pad_x + 2.;
                    if tx > left && tx + tw > right + 0.01 {
                        tx = left;
                        y += th + 0.4 * f;
                    }
                    let rect = Rect {
                        x: tx,
                        y,
                        w: tw,
                        h: th,
                    };
                    let (border, color, fill, glows, pulse) = match level {
                        Level::Ok => (OK.alpha(0.28), OK.alpha(0.7), None, vec![], false),
                        Level::Warning => (
                            WARN.alpha(0.7),
                            WARN,
                            None,
                            vec![glow(WARN.alpha(0.25), 8.)],
                            false,
                        ),
                        Level::Critical => (
                            CRIT.alpha(0.85),
                            CRIT,
                            Some(CRIT.alpha(0.1)),
                            vec![glow(CRIT.alpha(0.35), 10.)],
                            true,
                        ),
                        _ => (
                            Rgba::tint(t, 0.3),
                            Rgba::rgb(214, 202, 250, 0.62),
                            None,
                            vec![],
                            false,
                        ),
                    };
                    let start = b.items.len();
                    if let Some(fill) = fill {
                        b.push(Op::Fill {
                            rect,
                            top: fill,
                            bottom: fill,
                        });
                    }
                    b.glow(
                        Op::Border {
                            rect,
                            color: border,
                            dashed: false,
                        },
                        &glows,
                    );
                    b.text(tx + 1. + pad_x, y + 1. + pad_y, name, ts, color, &[]);
                    for item in &mut b.items[start..] {
                        item.pulse = pulse;
                    }
                    tx += tw + 0.4 * f;
                }
                y += th;
                margin = 0.6 * f;
                if !resources.is_empty() {
                    y += margin;
                    let rs = self.res_style();
                    let labels = ["CPU", "MEM", "DSK"]
                        .iter()
                        .map(|l| self.m.width(l, &base))
                        .fold(0., f32::max);
                    for (i, res) in resources.iter().enumerate() {
                        if i > 0 {
                            y += 0.45 * f;
                        }
                        let temp_style = TextStyle {
                            spacing: 0.08,
                            ..rs
                        };
                        let temp = upper(&res.temp);
                        let tw = self.m.width(&temp, &temp_style);
                        let room = inner - if tw > 0. { tw + 0.8 * f } else { 0. };
                        let name = fit(self.m, &upper(&res.name), &rs, room);
                        b.text(
                            left,
                            y,
                            &name,
                            rs,
                            Rgba::tint(t, 0.95),
                            &[glow(Rgba::tint(t, 0.5), 6.)],
                        );
                        b.text(right - tw, y, &temp, temp_style, VALUE, &[]);
                        y += rs.line;
                        for meter in &res.meters {
                            b.text(left, y, meter.label, base, LABEL, &[]);
                            let bx = left + labels + 0.8 * f;
                            let bw = 4.5 * f;
                            let by = (y + lh / 2. - 1.).round();
                            b.push(Op::Fill {
                                rect: Rect {
                                    x: bx,
                                    y: by,
                                    w: bw,
                                    h: 2.,
                                },
                                top: Rgba::tint(t, 0.18),
                                bottom: Rgba::tint(t, 0.18),
                            });
                            if meter.fill > 0. {
                                let color = if meter.hot { WARN } else { Rgba::tint(t, 1.) };
                                b.glow(
                                    Op::Fill {
                                        rect: Rect {
                                            x: bx,
                                            y: by,
                                            w: bw * meter.fill,
                                            h: 2.,
                                        },
                                        top: color,
                                        bottom: color,
                                    },
                                    &[glow(Rgba::tint(t, 0.9), 6.)],
                                );
                            }
                            let vs = TextStyle {
                                spacing: 0.06,
                                ..base
                            };
                            let vx = bx + bw + 0.8 * f;
                            let value = fit(self.m, &meter.text, &vs, right - vx);
                            let vw = self.m.width(&value, &vs);
                            b.text(right - vw, y, &value, vs, VALUE, &[]);
                            y += lh;
                        }
                    }
                    margin = 0.45 * f;
                }
                if !issues.is_empty() {
                    y += margin.max(0.45 * f);
                    b.push(Op::Fill {
                        rect: Rect {
                            x: left,
                            y,
                            w: inner,
                            h: 1.,
                        },
                        top: Rgba::tint(t, 0.14),
                        bottom: Rgba::tint(t, 0.14),
                    });
                    y += 1. + 0.35 * f;
                    for issue in issues {
                        b.text(left, y, issue.tag, base, LABEL, &[]);
                        let tx = left + 3.6 * f + 0.8 * f;
                        let (color, glows) = match issue.level {
                            Level::Warning => (WARN, vec![]),
                            Level::Critical => (CRIT, vec![glow(CRIT.alpha(0.45), 10.)]),
                            _ => (INK, vec![]),
                        };
                        self.line(
                            &mut b,
                            (tx, right),
                            y,
                            &upper(&issue.text),
                            base,
                            color,
                            &glows,
                        );
                        y += lh;
                    }
                    y += 0.35 * f;
                    b.push(Op::Fill {
                        rect: Rect {
                            x: left,
                            y,
                            w: inner,
                            h: 1.,
                        },
                        top: Rgba::tint(t, 0.14),
                        bottom: Rgba::tint(t, 0.14),
                    });
                    y += 1.;
                    margin = 0.5 * f;
                }
                y += margin;
                margin = 0.;
                if !info.is_empty() {
                    self.line(
                        &mut b,
                        (left, right),
                        y,
                        &upper(info),
                        mono(f, 1.55, 0.1),
                        DIM,
                        &[],
                    );
                    y += lh;
                }
                let style = mono(f * 0.82, 1.55, 0.2);
                self.line(&mut b, (left, right), y, stamp, style, STAMP, &[]);
                y += style.line;
            }
        }
        if let Some(snap) = &view.snap {
            let style = mono(f * 0.82, 1.55, 0.2);
            self.line(&mut b, (left, right), y, snap, style, STAMP, &[]);
            y += style.line;
        }
        y += margin + 0.8 * f + 1.;
        b.h = y;
        let frame = Rect {
            x: 0.,
            y: 0.,
            w: b.w,
            h: b.h,
        };
        let mut chrome = Block::default();
        chrome.push(Op::Fill {
            rect: frame,
            top: Rgba::rgb(14, 7, 34, 0.42),
            bottom: Rgba::rgb(6, 3, 16, 0.18),
        });
        chrome.push(Op::InsetGlow {
            rect: frame,
            color: Rgba::tint(t, 0.07),
            radius: 28.,
        });
        let border = if status == Level::Critical {
            CRIT.alpha(0.3)
        } else {
            Rgba::tint(t, 0.16)
        };
        chrome.push(Op::Border {
            rect: frame,
            color: border,
            dashed: status == Level::Lost,
        });
        let bracket = Rgba::tint(t, 0.8);
        let corner = [glow(Rgba::tint(t, 0.8), 4.)];
        let tl = vec![
            Seg::Move(-0.5, 11.5),
            Seg::Line(-0.5, -0.5),
            Seg::Line(11.5, -0.5),
        ];
        let (w, h) = (b.w, b.h);
        let br = vec![
            Seg::Move(w - 11.5, h + 0.5),
            Seg::Line(w + 0.5, h + 0.5),
            Seg::Line(w + 0.5, h - 11.5),
        ];
        chrome.glow(
            Op::Path {
                segs: tl,
                width: 1.,
                color: bracket,
                fill: false,
            },
            &corner,
        );
        chrome.glow(
            Op::Path {
                segs: br,
                width: 1.,
                color: bracket,
                fill: false,
            },
            &corner,
        );
        chrome.items.append(&mut b.items);
        b.items = chrome.items;
        b.pulse = status.pulses();
        b.faded = status == Level::Lost;
        b
    }
}

pub fn hud(
    m: &mut dyn Measure,
    view: &HudView,
    metrics: Metrics,
    tint: [f32; 3],
    right: bool,
) -> Block {
    Hud {
        m,
        f: metrics.font,
        t: tint,
        right,
    }
    .layout(view)
}

pub struct ClockInput<'a> {
    pub show_time: bool,
    pub time: &'a str,
    pub date: &'a str,
    pub weather: Option<&'a WeatherView>,
    pub snap: Option<&'a str>,
}

pub const TRACK_TOP: f32 = 0.68;
const ARTIST_OFFSET: f32 = 0.07;
const SONG_INK: Rgba = Rgba::rgb(247, 243, 255, 0.98);
const ARTIST_INK: Rgba = Rgba::rgb(214, 198, 248, 0.82);
const SHADOW: Rgba = Rgba::rgb(5, 2, 15, 0.75);

#[must_use]
pub fn track_styles(css_w: f32, css_h: f32) -> (TextStyle, TextStyle) {
    let song = (0.035 * css_h).min(0.058 * css_w);
    let artist = (0.017 * css_h).min(0.028 * css_w);
    (
        TextStyle {
            face: Face::Display,
            size: song,
            line: song * 1.15,
            weight: 600,
            spacing: -0.025,
        },
        TextStyle {
            face: Face::Mono,
            size: artist,
            line: artist,
            weight: 500,
            spacing: 0.42,
        },
    )
}

pub fn track(
    m: &mut dyn Measure,
    song: &str,
    artist: Option<&str>,
    css_w: f32,
    css_h: f32,
) -> Block {
    let (song_style, artist_style) = track_styles(css_w, css_h);
    let max = css_w * 0.86;
    let song = fit(m, song, &song_style, max);
    let artist = artist.map(|a| fit(m, &upper(a), &artist_style, max));
    let sw = m.width(&song, &song_style);
    let aw = artist.as_ref().map_or(0., |a| m.width(a, &artist_style));
    let w = sw.max(aw);
    let artist_y = ARTIST_OFFSET * css_h;
    let mut b = Block {
        w,
        h: if artist.is_some() {
            artist_y + artist_style.line
        } else {
            song_style.line
        },
        ..Block::default()
    };
    b.text(
        (w - sw) / 2.,
        0.,
        &song,
        song_style,
        SONG_INK,
        &[glow(SHADOW, 24.)],
    );
    if let Some(a) = artist.as_deref() {
        b.text((w - aw) / 2., artist_y, a, artist_style, ARTIST_INK, &[]);
    }
    b
}

#[allow(clippy::too_many_arguments)]
fn icon_ops(
    b: &mut Block,
    x: f32,
    y: f32,
    size: f32,
    width: f32,
    tint: [f32; 3],
    condition: &str,
    day: bool,
) {
    let k = size / 48.;
    for shape in icons::icon(condition, day) {
        let segs = shape
            .iter()
            .map(|s| s.map(|px, py| (x + px * k, y + py * k)))
            .collect();
        b.glow(
            Op::Path {
                segs,
                width: width * k,
                color: Rgba::tint(tint, 1.),
                fill: false,
            },
            &[glow(Rgba::tint(tint, 0.85), 4.)],
        );
    }
}

pub fn clock(
    m: &mut dyn Measure,
    input: &ClockInput,
    metrics: Metrics,
    tint: [f32; 3],
    right: bool,
) -> Block {
    let f = metrics.font;
    let mut rows: Vec<(f32, Block)> = Vec::new();
    let mut y = 0.;
    if input.show_time {
        let time_style = TextStyle {
            face: Face::Display,
            size: metrics.clock,
            line: metrics.clock * 0.95,
            weight: 200,
            spacing: 0.02,
        };
        let mut row = Block {
            w: m.width(input.time, &time_style),
            h: time_style.line,
            ..Block::default()
        };
        row.text(
            0.,
            0.,
            input.time,
            time_style,
            WHITE,
            &[
                glow(Rgba::tint(tint, 0.45), 18.),
                glow(Rgba::tint(tint, 0.18), 48.),
            ],
        );
        rows.push((y, row));
        y += time_style.line + 0.75 * f;
        let date_style = mono(f, 1., 0.34);
        let date = upper(input.date);
        let dash = 2.4 * f;
        let gap = 0.9 * f;
        let dw = m.width(&date, &date_style);
        let mut row = Block {
            w: dash + gap + dw,
            h: date_style.line,
            ..Block::default()
        };
        let (dash_x, text_x) = if right {
            (dw + gap, 0.)
        } else {
            (0., dash + gap)
        };
        let line_y = (0.7 * f).round() - 0.5;
        row.glow(
            Op::Fill {
                rect: Rect {
                    x: dash_x,
                    y: line_y,
                    w: dash,
                    h: 1.,
                },
                top: Rgba::tint(tint, 0.8),
                bottom: Rgba::tint(tint, 0.8),
            },
            &[glow(Rgba::tint(tint, 0.9), 6.)],
        );
        row.text(
            text_x,
            0.,
            &date,
            date_style,
            Rgba::tint(tint, 0.95),
            &[glow(Rgba::tint(tint, 0.5), 8.)],
        );
        rows.push((y, row));
        y += date_style.line;
    }
    if let Some(snap) = input.snap {
        let style = mono(f * 0.82, 1.55, 0.2);
        let mut row = Block {
            w: m.width(snap, &style),
            h: style.line,
            ..Block::default()
        };
        row.text(0., 0., snap, style, STAMP, &[]);
        y += 0.4 * f;
        rows.push((y, row));
        y += style.line;
    }
    if let Some(w) = input.weather {
        if !rows.is_empty() {
            y += 1.6 * f;
        }
        let base = mono(f, 1.3, 0.12);
        let temp_style = TextStyle {
            face: Face::Display,
            size: metrics.temp,
            line: metrics.temp,
            weight: 300,
            spacing: 0.,
        };
        let place_style = mono(f * 0.86, 1.3, 0.24);
        let icon = 5.6 * f;
        let place = w.place.as_deref().map(upper);
        let tw = m.width(&w.temp, &temp_style);
        let fw = m.width(&w.feels, &base);
        let pw = place.as_deref().map_or(0., |p| m.width(p, &place_style));
        let nw = tw.max(fw).max(pw);
        let nh = temp_style.line
            + 0.25 * f
            + base.line
            + place.as_ref().map_or(0., |_| 0.25 * f + place_style.line);
        let mut row = Block {
            w: icon + f + nw,
            h: icon.max(nh),
            ..Block::default()
        };
        let (ix, nx) = if right { (nw + f, 0.) } else { (0., icon + f) };
        let iy = (row.h - icon) / 2.;
        icon_ops(&mut row, ix, iy, icon, 1.5, tint, &w.condition, w.day);
        let align = |width: f32| if right { nx + nw - width } else { nx };
        let mut ny = (row.h - nh) / 2.;
        row.text(
            align(tw),
            ny,
            &w.temp,
            temp_style,
            WHITE,
            &[glow(Rgba::tint(tint, 0.4), 14.)],
        );
        ny += temp_style.line + 0.25 * f;
        row.text(
            align(fw),
            ny,
            &w.feels,
            base,
            Rgba::rgb(214, 202, 250, 0.62),
            &[],
        );
        ny += base.line + 0.25 * f;
        if let Some(p) = &place {
            row.text(
                align(pw),
                ny,
                p,
                place_style,
                Rgba::rgb(214, 202, 250, 0.4),
                &[],
            );
        }
        rows.push((y, row));
        y += rows.last().map_or(0., |r| r.1.h);
        let panel = 21. * f;
        if w.hours.len() >= 2 {
            y += 0.9 * f;
            let mut row = Block {
                w: panel,
                ..Block::default()
            };
            let chart_h = 2.6 * f;
            let s = (panel / 208.).min(chart_h / 26.);
            let ox = (panel - 208. * s) / 2. + 4. * s;
            let low = w
                .hours
                .iter()
                .map(|h| h.value)
                .fold(f64::INFINITY, f64::min);
            let high = w
                .hours
                .iter()
                .map(|h| h.value)
                .fold(f64::NEG_INFINITY, f64::max);
            let span = (high - low).max(1.);
            let step = 200. / (w.hours.len() - 1) as f32;
            let oy = (chart_h - 26. * s) / 2.;
            let points: Vec<(f32, f32)> = w
                .hours
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let py = 20. - ((h.value - low) / span) as f32 * 14.;
                    (ox + i as f32 * step * s, oy + py * s)
                })
                .collect();
            let segs = points
                .iter()
                .enumerate()
                .map(|(i, &(px, py))| {
                    if i == 0 {
                        Seg::Move(px, py)
                    } else {
                        Seg::Line(px, py)
                    }
                })
                .collect();
            let spark = [glow(Rgba::tint(tint, 0.8), 3.)];
            row.glow(
                Op::Path {
                    segs,
                    width: 1.2 * s,
                    color: Rgba::tint(tint, 0.9),
                    fill: false,
                },
                &spark,
            );
            for &(px, py) in &points {
                row.glow(
                    Op::Disc {
                        c: (px, py),
                        r: 1.6 * s,
                        color: Rgba::tint(tint, 1.),
                    },
                    &spark,
                );
            }
            let ls = mono(f * 0.86, 1.3, 0.04);
            let bs = TextStyle { weight: 500, ..ls };
            let ly = chart_h + 0.3 * f;
            let n = w.hours.len();
            let widths: Vec<f32> = w
                .hours
                .iter()
                .map(|h| m.width(&h.label, &ls).max(m.width(&h.temp, &bs)))
                .collect();
            let total: f32 = widths.iter().sum();
            let free = ((panel - total) / (n - 1) as f32).max(0.6 * f);
            let mut cx = 0.;
            for (h, cw) in w.hours.iter().zip(&widths) {
                let lw = m.width(&h.label, &ls);
                let tw = m.width(&h.temp, &bs);
                row.text(
                    cx + (cw - lw) / 2.,
                    ly,
                    &h.label,
                    ls,
                    Rgba::rgb(214, 202, 250, 0.45),
                    &[],
                );
                row.text(
                    cx + (cw - tw) / 2.,
                    ly + ls.line + 0.15 * ls.size,
                    &h.temp,
                    bs,
                    Rgba::rgb(240, 234, 255, 0.78),
                    &[],
                );
                cx += cw + free;
            }
            row.h = ly + 2. * ls.line + 0.15 * ls.size;
            rows.push((y, row));
            y += rows.last().map_or(0., |r| r.1.h);
        }
        if !w.days.is_empty() {
            y += f;
            let mut row = Block {
                w: panel,
                ..Block::default()
            };
            row.push(Op::Fill {
                rect: Rect {
                    x: 0.,
                    y: 0.,
                    w: panel,
                    h: 1.,
                },
                top: Rgba::tint(tint, 0.2),
                bottom: Rgba::tint(tint, 0.2),
            });
            let top = 1. + 0.7 * f;
            let gap = 1.4 * f;
            let cell = (panel - gap * 2.) / 3.;
            let dow = mono(f * 1.1, 1.3, 0.2);
            let rs = mono(f * 0.95, 1.3, 0.04);
            let small = 3.4 * f;
            let n = w.days.len() as f32;
            let start = if right {
                panel - n * cell - (n - 1.) * gap
            } else {
                0.
            };
            let mut bottom: f32 = 0.;
            for (i, d) in w.days.iter().enumerate() {
                let cx = start + i as f32 * (cell + gap) + cell / 2.;
                let mut cy = top;
                let dw = m.width(&d.dow, &dow);
                row.text(cx - dw / 2., cy, &d.dow, dow, Rgba::tint(tint, 0.95), &[]);
                cy += dow.line + 0.2 * f;
                icon_ops(
                    &mut row,
                    cx - small / 2.,
                    cy,
                    small,
                    1.8,
                    tint,
                    &d.condition,
                    true,
                );
                cy += small + 0.2 * f;
                let maxw = m.width(&d.max, &rs);
                let minw = m.width(&d.min, &rs);
                let total = maxw + 0.5 * f + minw;
                let x0 = cx - total / 2.;
                row.text(x0, cy, &d.max, rs, Rgba::rgb(240, 234, 255, 0.85), &[]);
                row.text(
                    x0 + maxw + 0.5 * f,
                    cy,
                    &d.min,
                    rs,
                    Rgba::rgb(214, 202, 250, 0.45),
                    &[],
                );
                bottom = bottom.max(cy + rs.line);
            }
            row.h = bottom;
            rows.push((y, row));
            y += rows.last().map_or(0., |r| r.1.h);
        }
    }
    let width = rows.iter().map(|r| r.1.w).fold(0., f32::max);
    let mut out = Block {
        w: width,
        h: y,
        ..Block::default()
    };
    for (top, row) in rows {
        let dx = if right { width - row.w } else { 0. };
        for mut item in row.items {
            item.op = shift(item.op, dx, top);
            out.items.push(item);
        }
    }
    out
}

fn shift(op: Op, dx: f32, dy: f32) -> Op {
    let r = |r: Rect| Rect {
        x: r.x + dx,
        y: r.y + dy,
        ..r
    };
    match op {
        Op::Fill { rect, top, bottom } => Op::Fill {
            rect: r(rect),
            top,
            bottom,
        },
        Op::Border {
            rect,
            color,
            dashed,
        } => Op::Border {
            rect: r(rect),
            color,
            dashed,
        },
        Op::InsetGlow {
            rect,
            color,
            radius,
        } => Op::InsetGlow {
            rect: r(rect),
            color,
            radius,
        },
        Op::Line { a, b, width, color } => Op::Line {
            a: (a.0 + dx, a.1 + dy),
            b: (b.0 + dx, b.1 + dy),
            width,
            color,
        },
        Op::Disc {
            c,
            r: radius,
            color,
        } => Op::Disc {
            c: (c.0 + dx, c.1 + dy),
            r: radius,
            color,
        },
        Op::Text {
            x,
            y,
            text,
            style,
            color,
        } => Op::Text {
            x: x + dx,
            y: y + dy,
            text,
            style,
            color,
        },
        Op::Path {
            segs,
            width,
            color,
            fill,
        } => Op::Path {
            segs: segs
                .into_iter()
                .map(|s| s.map(|x, y| (x + dx, y + dy)))
                .collect(),
            width,
            color,
            fill,
        },
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::hud::data::Snapshot;
    use crate::hud::format::{Link, hud_view, weather_view};

    pub struct Fixed;

    impl Measure for Fixed {
        fn width(&mut self, text: &str, style: &TextStyle) -> f32 {
            let n = text.chars().count() as f32;
            n * style.size * (0.6 + style.spacing)
        }
    }

    const ALERTS: &str = include_str!("../../../tests/fixtures/hud-alerts.json");
    const TINT: [f32; 3] = [0.65, 0.47, 1.];

    fn view(text: &str) -> HudView {
        let link = Link {
            data: Some(Snapshot::parse(text.as_bytes()).unwrap()),
            ok_at: Some(10.),
            failed: false,
            configured: true,
        };
        hud_view(&link, 20., &|_| "12:00:00".into())
    }

    #[test]
    fn viewport_metrics_follow_css_clamps() {
        let m = Metrics::for_viewport(2560.);
        assert!((m.font - 15.36).abs() < 1e-3);
        assert!((m.gap - 72.).abs() < 1e-3);
        assert!((m.clock - 138.24).abs() < 1e-3);
        let m = Metrics::for_viewport(800.);
        assert!((m.font - 11.).abs() < 1e-3);
        assert!((m.clock - 64.).abs() < 1e-3);
    }

    #[test]
    fn ellipsis_instead_of_overflow() {
        let style = mono(10., 1.55, 0.);
        let mut m = Fixed;
        assert_eq!(fit(&mut m, "SHORT", &style, 100.), "SHORT");
        let out = fit(&mut m, "ABCDEFGHIJKLMNOP", &style, 60.);
        assert_eq!(out, "ABCDEFGHI\u{2026}");
        assert!(m.width(&out, &style) <= 60.001);
        assert_eq!(fit(&mut m, "ABC", &style, 2.), "");
    }

    #[test]
    fn hud_box_stays_within_30em_and_text_fits() {
        let metrics = Metrics::for_viewport(2560.);
        let mut m = Fixed;
        let block = hud(&mut m, &view(ALERTS), metrics, TINT, true);
        let f = metrics.font;
        assert!(
            block.w >= 26. * f - 0.01 && block.w <= 30. * f + 0.01,
            "{}",
            block.w
        );
        for item in &block.items {
            if let Op::Text { x, text, style, .. } = &item.op {
                let w = Fixed.width(text, style);
                assert!(
                    x + w <= block.w - 1. - 1.1 * f + 0.5,
                    "{text} overflows: {} > {}",
                    x + w,
                    block.w
                );
            }
        }
        let texts = block.texts();
        assert!(texts.contains(&"CRITICAL"));
        assert!(texts.contains(&"866/931G"));
        assert!(texts.contains(&"11.2/32G"));
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("2 NOT READY") && t.ends_with('\u{2026}'))
        );
        assert!(texts.contains(&"SYNC 12:00:00"));
        assert_eq!(block.pulse, Some(1.1));
        assert!(block.items.iter().any(|i| i.pulse));
    }

    #[test]
    fn right_corners_right_align_lines_like_css() {
        let metrics = Metrics::for_viewport(2560.);
        let f = metrics.font;
        let x_of = |b: &Block, prefix: &str| {
            b.items.iter().find_map(|i| match &i.op {
                Op::Text { x, text, style, .. } if text.starts_with(prefix) => {
                    Some((*x, Fixed.width(text, style)))
                }
                _ => None,
            })
        };
        let r = hud(&mut Fixed, &view(ALERTS), metrics, TINT, true);
        let (x, w) = x_of(&r, "SYNC").unwrap();
        assert!((x + w - (r.w - 1. - 1.1 * f)).abs() < 0.01);
        let l = hud(&mut Fixed, &view(ALERTS), metrics, TINT, false);
        let (x, _) = x_of(&l, "SYNC").unwrap();
        assert!((x - (1. + 1.1 * f)).abs() < 0.01);
        let (x, _) = x_of(&l, "PVE DSK").unwrap();
        assert!((x - (1. + 1.1 * f + 4.4 * f)).abs() < 0.01);
    }

    #[test]
    fn message_state_has_no_pulse() {
        let mut m = Fixed;
        let v = hud_view(&Link::default(), 0., &|_| String::new());
        let block = hud(&mut m, &v, Metrics::for_viewport(1920.), TINT, false);
        assert_eq!(block.pulse, None);
        assert!(block.texts().contains(&"SET SERVER URL AND TOKEN"));
        assert!(block.texts().contains(&"NO DATA"));
    }

    #[test]
    fn clock_weather_layout_mirrors_for_right_corners() {
        let snap = Snapshot::parse(ALERTS.as_bytes()).unwrap();
        let w = weather_view(snap.weather.as_ref().unwrap());
        let input = ClockInput {
            show_time: true,
            time: "14:05",
            date: "пятница, 18 декабря",
            weather: Some(&w),
            snap: Some("SNAP 14:05:09"),
        };
        let metrics = Metrics::for_viewport(2560.);
        let mut m = Fixed;
        let left = clock(&mut m, &input, metrics, TINT, false);
        let right = clock(&mut m, &input, metrics, TINT, true);
        assert!((left.w - right.w).abs() < 0.01);
        assert!(left.texts().contains(&"ПЯТНИЦА, 18 ДЕКАБРЯ"));
        assert!(left.texts().contains(&"14:00"));
        assert!(left.texts().contains(&"пт"));
        assert!(left.texts().contains(&"SNAP 14:05:09"));
        let first_x = |b: &Block, needle: &str| {
            b.items.iter().find_map(|i| match &i.op {
                Op::Text { x, text, .. } if text == needle => Some(*x),
                _ => None,
            })
        };
        assert!(first_x(&left, "SNAP 14:05:09").unwrap() < 0.01);
        let snap_right = first_x(&right, "SNAP 14:05:09").unwrap();
        let snap_w = Fixed.width("SNAP 14:05:09", &mono(metrics.font * 0.82, 1.55, 0.2));
        assert!((snap_right + snap_w - right.w).abs() < 0.01);
    }

    #[test]
    fn track_centres_song_and_uppercases_artist() {
        let b = track(&mut Fixed, "Song", Some("Band"), 1920., 1080.);
        assert_eq!(b.texts(), vec!["Song", "BAND"]);
        let xs: Vec<f32> = b
            .items
            .iter()
            .filter_map(|i| match &i.op {
                Op::Text { x, text, style, .. } => Some(x + Fixed.width(text, style) / 2.),
                _ => None,
            })
            .collect();
        assert!((xs[0] - b.w / 2.).abs() < 0.01 && (xs[1] - b.w / 2.).abs() < 0.01);
        let alone = track(&mut Fixed, "Song", None, 1920., 1080.);
        assert_eq!(alone.texts(), vec!["Song"]);
        assert!(alone.h < b.h);
    }

    #[test]
    fn track_ellipsizes_long_titles() {
        let long = "x".repeat(400);
        let b = track(&mut Fixed, &long, None, 800., 600.);
        assert!(b.texts()[0].ends_with(ELLIPSIS));
        assert!(b.w <= 800. * 0.86 + 0.01);
    }
}
