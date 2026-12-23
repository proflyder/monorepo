use super::layout::Rgba;
use serde::Deserialize;

pub const BACKGROUND_HUE: f32 = 292.;
pub const ORB_HUE: f32 = 225.;
pub const TEXT: f32 = 4.5;
pub const GRAPHIC: f32 = 3.;
pub const TRACK: f32 = 1.8;
pub const SCRIM_LIMIT: f32 = 0.06;
pub const LEVELS: [f32; 11] = [
    0.012, 0.025, 0.04, 0.06, 0.085, 0.12, 0.17, 0.25, 0.4, 0.65, 1.,
];
pub const STATIC_LEVEL: usize = 2;
const RISE_SECS: f32 = 0.5;
const FALL_SECS: f32 = 1.;
const FALL_MARGIN: f32 = 0.8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    #[default]
    Orb,
    Lilac,
    Dual,
}

impl std::str::FromStr for Scheme {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "orb" => Ok(Self::Orb),
            "lilac" => Ok(Self::Lilac),
            "dual" => Ok(Self::Dual),
            _ => Err(format!("unknown palette {s:?}")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub hue: f32,
    pub chroma: f32,
}

const fn tone(hue: f32, chroma: f32) -> Tone {
    Tone { hue, chroma }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub neutral: Tone,
    pub accent_text: Tone,
    pub accent: Tone,
    pub rule: Tone,
    pub ok: Tone,
    pub warn: Tone,
    pub crit: Tone,
}

impl Scheme {
    #[must_use]
    pub const fn tones(self) -> Tones {
        let neutral = tone(BACKGROUND_HUE, 0.03);
        let status = (tone(180., 0.12), tone(75., 0.14), tone(25., 0.2));
        let (accent_text, accent, rule) = match self {
            Self::Orb => (
                tone(ORB_HUE, 0.1),
                tone(ORB_HUE, 0.12),
                tone(ORB_HUE + 20., 0.06),
            ),
            Self::Lilac => (
                tone(BACKGROUND_HUE, 0.13),
                tone(BACKGROUND_HUE, 0.16),
                tone(BACKGROUND_HUE, 0.08),
            ),
            Self::Dual => (
                tone(BACKGROUND_HUE + 30., 0.12),
                tone(ORB_HUE, 0.12),
                tone(BACKGROUND_HUE, 0.07),
            ),
        };
        Tones {
            neutral,
            accent_text,
            accent,
            rule,
            ok: status.0,
            warn: status.1,
            crit: status.2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Role {
    pub tone: Tone,
    pub floor: f32,
    pub target: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bright: Rgba,
    pub value: Rgba,
    pub ink: Rgba,
    pub label: Rgba,
    pub dim: Rgba,
    pub stamp: Rgba,
    pub accent_text: Rgba,
    pub accent: Rgba,
    pub rule: Rgba,
    pub track: Rgba,
    pub ok: Rgba,
    pub ok_line: Rgba,
    pub warn: Rgba,
    pub warn_line: Rgba,
    pub crit: Rgba,
    pub crit_line: Rgba,
    pub idle: Rgba,
    pub scrim: Rgba,
    pub backdrop: (Rgba, Rgba),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roles {
    pub bright: Role,
    pub value: Role,
    pub ink: Role,
    pub label: Role,
    pub dim: Role,
    pub stamp: Role,
    pub accent_text: Role,
    pub accent: Role,
    pub rule: Role,
    pub track: Role,
    pub ok: Role,
    pub ok_line: Role,
    pub warn: Role,
    pub warn_line: Role,
    pub crit: Role,
    pub crit_line: Role,
}

const fn role(tone: Tone, floor: f32, target: f32) -> Role {
    Role {
        tone,
        floor,
        target,
    }
}

impl Roles {
    #[must_use]
    pub const fn of(scheme: Scheme) -> Self {
        let t = scheme.tones();
        Self {
            bright: role(t.neutral, 0.97, TEXT),
            value: role(t.neutral, 0.92, TEXT),
            ink: role(t.neutral, 0.84, TEXT),
            label: role(t.neutral, 0.76, TEXT),
            dim: role(t.neutral, 0.7, TEXT),
            stamp: role(t.neutral, 0.64, TEXT),
            accent_text: role(t.accent_text, 0.78, TEXT),
            accent: role(t.accent, 0.74, GRAPHIC),
            rule: role(t.rule, 0.5, GRAPHIC),
            track: role(t.rule, 0.34, TRACK),
            ok: role(t.ok, 0.84, TEXT),
            ok_line: role(t.ok, 0.55, GRAPHIC),
            warn: role(t.warn, 0.84, TEXT),
            warn_line: role(t.warn, 0.6, GRAPHIC),
            crit: role(t.crit, 0.7, TEXT),
            crit_line: role(t.crit, 0.6, GRAPHIC),
        }
    }

    #[must_use]
    pub fn all(&self) -> [(&'static str, Role); 16] {
        [
            ("bright", self.bright),
            ("value", self.value),
            ("ink", self.ink),
            ("label", self.label),
            ("dim", self.dim),
            ("stamp", self.stamp),
            ("accent_text", self.accent_text),
            ("accent", self.accent),
            ("rule", self.rule),
            ("track", self.track),
            ("ok", self.ok),
            ("ok_line", self.ok_line),
            ("warn", self.warn),
            ("warn_line", self.warn_line),
            ("crit", self.crit),
            ("crit_line", self.crit_line),
        ]
    }
}

#[must_use]
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[must_use]
pub fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    }
}

#[must_use]
pub fn luminance(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb.map(srgb_to_linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[must_use]
pub fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn oklch_linear(l: f32, c: f32, h: f32) -> [f32; 3] {
    let (s, co) = h.to_radians().sin_cos();
    let (a, b) = (c * co, c * s);
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_35 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    [
        4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3,
        -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3,
        -0.004_196_086 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
    ]
}

fn in_gamut(rgb: [f32; 3]) -> bool {
    rgb.iter().all(|c| (-1e-4..=1. + 1e-4).contains(c))
}

#[must_use]
pub fn oklch(l: f32, c: f32, h: f32) -> [f32; 3] {
    let l = l.clamp(0., 1.);
    let mut fit = oklch_linear(l, c, h);
    if !in_gamut(fit) {
        let (mut lo, mut hi) = (0., c);
        for _ in 0..20 {
            let mid = f32::midpoint(lo, hi);
            if in_gamut(oklch_linear(l, mid, h)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        fit = oklch_linear(l, lo, h);
    }
    fit.map(|v| linear_to_srgb(v.clamp(0., 1.)))
}

fn gray(y: f32) -> f32 {
    linear_to_srgb(y.clamp(0., 1.))
}

#[must_use]
pub fn over(fg: [f32; 3], alpha: f32, bg: f32) -> f32 {
    let g = gray(bg);
    luminance(fg.map(|c| c * alpha + g * (1. - alpha)))
}

#[must_use]
pub fn shown(rgb: [f32; 3], opacity: f32, bg: f32) -> f32 {
    contrast(over(rgb, opacity, bg), bg)
}

#[must_use]
pub fn solve(role: Role, bg: f32, opacity: f32) -> [f32; 3] {
    let Tone { hue, chroma } = role.tone;
    let at = |l: f32| oklch(l, chroma, hue);
    if shown(at(role.floor), opacity, bg) >= role.target {
        return at(role.floor);
    }
    if shown(at(1.), opacity, bg) < role.target {
        return at(1.);
    }
    let (mut lo, mut hi) = (role.floor, 1.);
    for _ in 0..24 {
        let mid = f32::midpoint(lo, hi);
        if shown(at(mid), opacity, bg) >= role.target {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    at(hi)
}

fn lift(role: Role, min_y: f32) -> [f32; 3] {
    let Tone { hue, chroma } = role.tone;
    let (mut lo, mut hi) = (role.floor, 1.);
    for _ in 0..24 {
        let mid = f32::midpoint(lo, hi);
        if luminance(oklch(mid, chroma, hue)) >= min_y {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    oklch(hi, chroma, hue)
}

#[must_use]
pub fn scrim_alpha(bg: f32) -> f32 {
    let dark = luminance(oklch(0.16, 0.04, BACKGROUND_HUE));
    if bg <= SCRIM_LIMIT {
        0.
    } else {
        ((bg - SCRIM_LIMIT) / (bg - dark)).clamp(0., 0.9)
    }
}

fn rgba(rgb: [f32; 3]) -> Rgba {
    Rgba {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a: 1.,
    }
}

impl Palette {
    #[must_use]
    pub fn resolve(scheme: Scheme, bg: f32, opacity: f32) -> Self {
        let scrim = scrim_alpha(bg);
        let dark = oklch(0.16, 0.04, BACKGROUND_HUE);
        let dark_y = luminance(dark);
        let under = bg * (1. - scrim) + dark_y * scrim;
        let roles = Roles::of(scheme);
        let mut ladder = 0f32;
        let mut pick = |role: Role, ordered: bool| {
            let mut rgb = solve(role, under, opacity);
            if ordered {
                let y = luminance(rgb);
                if y < ladder {
                    rgb = lift(role, ladder);
                }
                ladder = luminance(rgb) * 0.999;
            }
            rgba(rgb)
        };
        let stamp = pick(roles.stamp, true);
        let dim = pick(roles.dim, true);
        let label = pick(roles.label, true);
        let ink = pick(roles.ink, true);
        let value = pick(roles.value, true);
        let bright = pick(roles.bright, true);
        let fill = |a: f32| Rgba { a, ..rgba(dark) };
        Self {
            bright,
            value,
            ink,
            label,
            dim,
            stamp,
            accent_text: pick(roles.accent_text, false),
            accent: pick(roles.accent, false),
            rule: pick(roles.rule, false),
            track: pick(roles.track, false),
            ok: pick(roles.ok, false),
            ok_line: pick(roles.ok_line, false),
            warn: pick(roles.warn, false),
            warn_line: pick(roles.warn_line, false),
            crit: pick(roles.crit, false),
            crit_line: pick(roles.crit_line, false),
            idle: rgba(oklch(0.62, 0.03, BACKGROUND_HUE)),
            scrim: fill(scrim),
            backdrop: (fill(scrim.max(0.42)), fill(scrim.max(0.18))),
        }
    }

    #[must_use]
    pub fn at_level(scheme: Scheme, level: usize, opacity: f32) -> Self {
        Self::resolve(scheme, LEVELS[level.min(LEVELS.len() - 1)], opacity)
    }
}

#[must_use]
pub fn level_for(y: f32) -> usize {
    LEVELS
        .iter()
        .position(|&l| y <= l)
        .unwrap_or(LEVELS.len() - 1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adapt {
    pub y: f32,
    pub level: usize,
    pub at: Option<f64>,
}

impl Default for Adapt {
    fn default() -> Self {
        Self {
            y: LEVELS[STATIC_LEVEL],
            level: STATIC_LEVEL,
            at: None,
        }
    }
}

impl Adapt {
    pub fn jump(&mut self, sample: f32, now: f64) -> bool {
        let before = self.level;
        self.y = sample;
        self.level = level_for(sample);
        self.at = Some(now);
        before != self.level
    }

    #[must_use]
    pub fn holds(&self, sample: f32) -> bool {
        sample <= LEVELS[self.level]
            && (self.level == 0 || sample >= LEVELS[self.level - 1] * FALL_MARGIN)
    }

    pub fn feed(&mut self, sample: f32, now: f64) -> bool {
        let Some(at) = self.at else {
            return self.jump(sample, now);
        };
        let dt = (now - at).max(0.) as f32;
        self.at = Some(now);
        let tau = if sample > self.y {
            RISE_SECS
        } else {
            FALL_SECS
        };
        self.y += (sample - self.y) * (1. - (-dt / tau).exp());
        let before = self.level;
        if self.y > LEVELS[self.level] {
            self.level = level_for(self.y);
        } else if self.level > 0 && self.y < LEVELS[self.level - 1] * FALL_MARGIN {
            self.level = level_for(self.y / FALL_MARGIN).min(self.level - 1);
        }
        before != self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPACITY: f32 = 0.85;
    const SCHEMES: [Scheme; 3] = [Scheme::Orb, Scheme::Lilac, Scheme::Dual];
    const REFERENCE_DARK: [u8; 3] = [0x0b, 0x07, 0x16];
    const REFERENCE_PANEL: [u8; 3] = [0x2a, 0x1a, 0x55];

    fn simulate_deuteranopia(rgb: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = rgb.map(srgb_to_linear);
        [
            0.367_322 * r + 0.860_646 * g - 0.227_968 * b,
            0.280_085 * r + 0.672_501 * g + 0.047_413_9 * b,
            -0.011_820 * r + 0.042_940 * g + 0.968_881 * b,
        ]
        .map(|c| linear_to_srgb(c.clamp(0., 1.)))
    }

    fn simulate_protanopia(rgb: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = rgb.map(srgb_to_linear);
        [
            0.152_286 * r + 1.052_583 * g - 0.204_868 * b,
            0.114_503 * r + 0.786_281 * g + 0.099_216 * b,
            -0.003_882 * r - 0.048_116 * g + 1.051_998 * b,
        ]
        .map(|c| linear_to_srgb(c.clamp(0., 1.)))
    }

    fn oklab_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let lab = |rgb: [f32; 3]| {
            let [r, g, b] = rgb.map(srgb_to_linear);
            let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
            let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
            let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
            [
                0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
                1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
                0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
            ]
        };
        let (p, q) = (lab(a), lab(b));
        ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
    }

    fn reference(rgb: [u8; 3]) -> f32 {
        luminance(rgb.map(|c| f32::from(c) / 255.))
    }

    fn rgb(c: Rgba) -> [f32; 3] {
        [c.r, c.g, c.b]
    }

    fn effective(bg: f32, p: &Palette) -> f32 {
        let a = p.scrim.a;
        bg * (1. - a) + luminance(rgb(p.scrim)) * a
    }

    fn check(scheme: Scheme, bg: f32, p: &Palette) {
        let roles = Roles::of(scheme);
        let under = effective(bg, p);
        let colors = [
            p.bright,
            p.value,
            p.ink,
            p.label,
            p.dim,
            p.stamp,
            p.accent_text,
            p.accent,
            p.rule,
            p.track,
            p.ok,
            p.ok_line,
            p.warn,
            p.warn_line,
            p.crit,
            p.crit_line,
        ];
        for ((name, role), color) in roles.all().into_iter().zip(colors) {
            let k = shown(rgb(color), OPACITY, under);
            assert!(
                k >= role.target - 0.01,
                "{scheme:?} {name} on Y={bg}: {k:.2} < {}",
                role.target
            );
        }
    }

    #[test]
    fn static_palette_meets_contrast_on_reference_backgrounds() {
        for scheme in SCHEMES {
            let p = Palette::at_level(scheme, STATIC_LEVEL, OPACITY);
            for bg in [REFERENCE_DARK, REFERENCE_PANEL] {
                let y = reference(bg);
                assert!(y <= LEVELS[STATIC_LEVEL], "{y}");
                check(scheme, y, &p);
            }
        }
    }

    #[test]
    fn every_level_meets_contrast_up_to_its_bound() {
        for scheme in SCHEMES {
            for (level, &bound) in LEVELS.iter().enumerate() {
                let p = Palette::at_level(scheme, level, OPACITY);
                check(scheme, bound, &p);
            }
        }
    }

    #[test]
    fn hierarchy_survives_adaptation() {
        for scheme in SCHEMES {
            for level in 0..LEVELS.len() {
                let p = Palette::at_level(scheme, level, OPACITY);
                let ys: Vec<f32> = [p.stamp, p.dim, p.label, p.ink, p.value, p.bright]
                    .into_iter()
                    .map(|c| luminance(rgb(c)))
                    .collect();
                assert!(ys.windows(2).all(|w| w[0] <= w[1] + 1e-4), "{ys:?}");
            }
        }
    }

    #[test]
    fn hues_stay_fixed_while_lightness_adapts() {
        let dark = Palette::at_level(Scheme::Orb, 0, OPACITY);
        let bright = Palette::at_level(Scheme::Orb, 7, OPACITY);
        let hue = |c: Rgba| {
            let [r, g, b] = rgb(c);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            (max - min, (g - r, b - g))
        };
        assert!(luminance(rgb(bright.accent)) >= luminance(rgb(dark.accent)));
        assert!(hue(dark.accent).0 > 0.1 && hue(bright.accent).0 > 0.05);
        assert!(dark.accent.b > dark.accent.r && bright.accent.b > bright.accent.r);
    }

    #[test]
    fn status_colors_stay_apart_for_color_blind_viewers() {
        for scheme in SCHEMES {
            let p = Palette::at_level(scheme, STATIC_LEVEL, OPACITY);
            let pairs = [(p.ok, p.warn), (p.warn, p.crit), (p.ok, p.crit)];
            for sim in [simulate_deuteranopia, simulate_protanopia] {
                for (a, b) in pairs {
                    let d = oklab_distance(sim(rgb(a)), sim(rgb(b)));
                    assert!(d > 0.08, "{scheme:?} {a:?} vs {b:?}: {d}");
                }
            }
        }
    }

    #[test]
    fn scrim_appears_only_on_bright_backgrounds() {
        assert!(scrim_alpha(SCRIM_LIMIT) < 1e-6 && scrim_alpha(LEVELS[STATIC_LEVEL]) < 1e-6);
        assert!(scrim_alpha(0.4) > 0.5);
        let p = Palette::resolve(Scheme::Orb, 0.4, OPACITY);
        assert!(effective(0.4, &p) <= SCRIM_LIMIT + 1e-3);
    }

    #[test]
    fn adaptation_is_smooth_and_hysteretic() {
        let mut a = Adapt::default();
        assert!(a.jump(0.005, 0.));
        assert_eq!(a.level, 0);
        let mut now = 0.;
        let mut changes = 0;
        for i in 0..40 {
            now += 0.25;
            let beat = if i % 2 == 0 { 0.03 } else { 0.005 };
            changes += usize::from(a.feed(beat, now));
        }
        assert!(changes <= 2, "{changes}");
        let start = a.level;
        for _ in 0..8 {
            now += 0.25;
            a.feed(0.3, now);
        }
        assert!(a.level > start && LEVELS[a.level] >= a.y);
        let high = a.level;
        now += 0.25;
        a.feed(LEVELS[high - 1] * 0.95, now);
        assert_eq!(a.level, high);
    }

    #[test]
    fn holds_matches_the_hysteresis_band() {
        let mut a = Adapt::default();
        a.jump(0.03, 0.);
        assert_eq!(a.level, 2);
        assert!(a.holds(0.03));
        assert!(a.holds(LEVELS[2]));
        assert!(a.holds(LEVELS[1] * FALL_MARGIN));
        assert!(!a.holds(LEVELS[2] * 1.01));
        assert!(!a.holds(LEVELS[1] * FALL_MARGIN * 0.99));
        let mut now = 0.;
        for _ in 0..40 {
            now += 8.;
            assert!(!a.feed(0.03, now));
        }
    }
}
