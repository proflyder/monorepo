use super::layout::{Face, Measure, TextStyle};
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, fontdb,
};

pub const MONO_STACK: &[&str] = &[
    "Cascadia Mono",
    "JetBrains Mono",
    "Consolas",
    "SF Mono",
    "SFMono-Regular",
    ".SF NS Mono",
    "Menlo",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
];
pub const DISPLAY_STACK: &[&str] = &[
    "Segoe UI Variable Display",
    "Segoe UI",
    "SF Pro Display",
    "Helvetica Neue",
    "Arial",
    "DejaVu Sans",
    "Liberation Sans",
    "Noto Sans",
];

pub struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    mono: Option<String>,
    display: Option<String>,
}

fn resolve(db: &fontdb::Database, stack: &[&str]) -> Option<String> {
    stack.iter().find_map(|wanted| {
        db.faces()
            .flat_map(|f| f.families.iter())
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(name, _)| name.clone())
    })
}

impl Fonts {
    #[must_use]
    pub fn system() -> Self {
        Self::with(FontSystem::new())
    }

    #[must_use]
    pub fn with(system: FontSystem) -> Self {
        let mono = resolve(system.db(), MONO_STACK);
        let display = resolve(system.db(), DISPLAY_STACK);
        Self {
            system,
            cache: SwashCache::new(),
            mono,
            display,
        }
    }

    #[must_use]
    pub fn has_faces(&self) -> bool {
        self.system.db().faces().next().is_some()
    }

    #[must_use]
    pub fn families(&self) -> (Option<&str>, Option<&str>) {
        (self.mono.as_deref(), self.display.as_deref())
    }

    fn attrs(&self, style: &TextStyle) -> Attrs<'_> {
        let family = match style.face {
            Face::Mono => self.mono.as_deref().map_or(Family::Monospace, Family::Name),
            Face::Display => self
                .display
                .as_deref()
                .map_or(Family::SansSerif, Family::Name),
        };
        Attrs::new()
            .family(family)
            .weight(Weight(style.weight))
            .letter_spacing(style.spacing)
    }

    fn buffer(&mut self, text: &str, style: &TextStyle, scale: f32) -> Buffer {
        let metrics = Metrics::new(style.size * scale, style.line * scale);
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let attrs = self.attrs(style).clone();
        let attrs = attrs.letter_spacing(style.spacing);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
    }

    pub fn draw(
        &mut self,
        text: &str,
        style: &TextStyle,
        scale: f32,
        mut plot: impl FnMut(i32, i32, u8),
    ) {
        let mut buffer = self.buffer(text, style, scale);
        buffer.draw(
            &mut self.system,
            &mut self.cache,
            Color::rgba(255, 255, 255, 255),
            |x, y, w, h, color| {
                let a = color.a();
                if a == 0 {
                    return;
                }
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        plot(x + dx, y + dy, a);
                    }
                }
            },
        );
    }
}

impl Measure for Fonts {
    fn width(&mut self, text: &str, style: &TextStyle) -> f32 {
        if text.is_empty() {
            return 0.;
        }
        let buffer = self.buffer(text, style, 1.);
        buffer.layout_runs().map(|r| r.line_w).fold(0., f32::max)
    }
}
