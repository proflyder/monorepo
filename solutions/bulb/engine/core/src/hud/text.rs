use super::layout::{Face, Measure, TextStyle};
use cosmic_text::skrifa::{FontRef, MetadataProvider};
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, fontdb,
};
use std::collections::HashMap;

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

pub const SUBSTITUTE_STACK: &[&str] = &[
    "Segoe UI Symbol",
    "Microsoft YaHei UI",
    "Yu Gothic UI",
    "Malgun Gothic",
    "Leelawadee UI",
    "Nirmala UI",
    "Segoe UI Emoji",
    "PingFang SC",
    "Hiragino Sans",
    "Hiragino Sans GB",
    "Apple SD Gothic Neo",
    "Geeza Pro",
    "Thonburi",
    "Kohinoor Devanagari",
    "Apple Symbols",
    "Arial Unicode MS",
    "Apple Color Emoji",
    "Noto Sans",
    "Noto Sans CJK SC",
    "Noto Sans Arabic",
    "Noto Sans Symbols",
    "DejaVu Sans",
    "Noto Color Emoji",
];
const NEVER: &[&str] = &[".LastResort", "LastResort", "Last Resort"];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Substitute {
    family: String,
    weight: u16,
}

struct Reserve {
    db: fontdb::Database,
    found: HashMap<(char, u16), Option<Substitute>>,
}

fn covers(db: &fontdb::Database, id: fontdb::ID, c: char) -> bool {
    db.with_face_data(id, |data, index| {
        FontRef::from_index(data, index).is_ok_and(|font| font.charmap().map(c).is_some())
    })
    .unwrap_or(false)
}

impl Reserve {
    fn new(db: fontdb::Database) -> Self {
        Self {
            db,
            found: HashMap::new(),
        }
    }

    fn known(&self, c: char, weight: u16) -> Option<&Substitute> {
        self.found.get(&(c, weight))?.as_ref()
    }

    fn face(&self, c: char, weight: u16) -> Option<&fontdb::FaceInfo> {
        let mut faces: Vec<(usize, &fontdb::FaceInfo)> = self
            .db
            .faces()
            .filter_map(|face| Some((rank(face)?, face)))
            .collect();
        faces.sort_by_key(|(rank, face)| {
            (
                *rank,
                face.style != fontdb::Style::Normal,
                face.weight.0.abs_diff(weight),
            )
        });
        faces
            .into_iter()
            .map(|(_, face)| face)
            .find(|face| covers(&self.db, face.id, c))
    }

    fn look_up(&mut self, c: char, weight: u16, into: &mut FontSystem) -> bool {
        if self.found.contains_key(&(c, weight)) {
            return false;
        }
        let substitute = self.face(c, weight).and_then(|face| {
            add_face(into.db_mut(), face);
            Some(Substitute {
                family: face.families.first()?.0.clone(),
                weight: face.weight.0,
            })
        });
        let any = substitute.is_some();
        self.found.insert((c, weight), substitute);
        any
    }
}

fn rank(face: &fontdb::FaceInfo) -> Option<usize> {
    let named = |wanted: &str| {
        face.families
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(wanted))
    };
    if NEVER.iter().any(|n| named(n)) {
        return None;
    }
    let rank = SUBSTITUTE_STACK.iter().position(|n| named(n));
    Some(rank.unwrap_or(SUBSTITUTE_STACK.len()))
}

fn add_face(db: &mut fontdb::Database, face: &fontdb::FaceInfo) {
    let present = db
        .faces()
        .any(|f| f.post_script_name == face.post_script_name && f.families == face.families);
    if !present {
        db.load_font_source(face.source.clone());
    }
}

pub struct Fonts {
    system: FontSystem,
    reserve: Reserve,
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

#[must_use]
pub fn slim_db(all: &fontdb::Database, families: &[String]) -> fontdb::Database {
    let mut db = fontdb::Database::new();
    let keep = |face: &fontdb::FaceInfo| {
        face.families
            .iter()
            .any(|(name, _)| families.iter().any(|f| f.eq_ignore_ascii_case(name)))
    };
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for face in all.faces().filter(|f| keep(f)) {
        match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                if !files.contains(path) {
                    files.push(path.clone());
                }
            }
            fontdb::Source::Binary(data) => {
                db.load_font_source(fontdb::Source::Binary(data.clone()));
            }
        }
    }
    for path in files {
        db.load_font_file(&path).ok();
    }
    db.set_monospace_family(all.family_name(&Family::Monospace).to_owned());
    db.set_sans_serif_family(all.family_name(&Family::SansSerif).to_owned());
    db
}

fn spans<'t, 'f>(
    text: &'t str,
    known: impl Fn(char) -> Option<&'f Substitute>,
) -> impl Iterator<Item = (&'t str, Option<&'f Substitute>)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let found = known(rest.chars().next()?);
        let end = rest
            .char_indices()
            .find(|(_, c)| known(*c) != found)
            .map_or(rest.len(), |(i, _)| i);
        let (part, tail) = rest.split_at(end);
        rest = tail;
        Some((part, found))
    })
}

impl Fonts {
    #[must_use]
    pub fn system() -> Self {
        let (locale, all) = FontSystem::new().into_locale_and_db();
        let wanted: Vec<String> = [resolve(&all, MONO_STACK), resolve(&all, DISPLAY_STACK)]
            .into_iter()
            .flatten()
            .collect();
        let slim = slim_db(&all, &wanted);
        if slim.faces().next().is_none() {
            return Self::with(FontSystem::new_with_locale_and_db(locale, all));
        }
        Self::with_reserve(FontSystem::new_with_locale_and_db(locale, slim), all)
    }

    #[must_use]
    pub fn with(system: FontSystem) -> Self {
        Self::with_reserve(system, fontdb::Database::new())
    }

    #[must_use]
    pub fn with_reserve(system: FontSystem, reserve: fontdb::Database) -> Self {
        let mono = resolve(system.db(), MONO_STACK);
        let display = resolve(system.db(), DISPLAY_STACK);
        Self {
            system,
            reserve: Reserve::new(reserve),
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
        let buffer = self.shape(text, style, scale);
        if self.substitute(&buffer, text, style.weight) {
            return self.shape(text, style, scale);
        }
        buffer
    }

    fn substitute(&mut self, buffer: &Buffer, text: &str, weight: u16) -> bool {
        let missing: Vec<char> = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().filter(|g| g.glyph_id == 0))
            .filter_map(|g| text.get(g.start..g.end))
            .flat_map(str::chars)
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .collect();
        let mut loaded = false;
        for c in missing {
            loaded |= self.reserve.look_up(c, weight, &mut self.system);
        }
        loaded
    }

    fn shape(&mut self, text: &str, style: &TextStyle, scale: f32) -> Buffer {
        let metrics = Metrics::new(style.size * scale, style.line * scale);
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_size(None, None);
        let attrs = self.attrs(style);
        let spans = spans(text, |c| self.reserve.known(c, style.weight)).map(|(part, found)| {
            let attrs = found.map_or_else(
                || attrs.clone(),
                |f| {
                    attrs
                        .clone()
                        .family(Family::Name(&f.family))
                        .weight(Weight(f.weight))
                },
            );
            (part, attrs)
        });
        buffer.set_rich_text(spans, &attrs, Shaping::Advanced, None);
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

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: TextStyle = TextStyle {
        face: Face::Display,
        size: 24.,
        line: 30.,
        weight: 600,
        spacing: 0.,
    };

    fn missing(fonts: &mut Fonts, text: &str) -> usize {
        fonts
            .buffer(text, &STYLE, 1.)
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .filter(|g| g.glyph_id == 0)
            .count()
    }

    #[test]
    fn titles_outside_the_chosen_families_load_a_system_face() {
        let mut fonts = Fonts::system();
        let titles = ["夜に駆ける", "비밀의 화원", "أغنية", "Love ♥ 夜"];
        let drawable: Vec<&str> = titles
            .into_iter()
            .filter(|title| {
                title.chars().filter(|c| !c.is_ascii()).all(|c| {
                    let db = &fonts.reserve.db;
                    db.faces().any(|f| rank(f).is_some() && covers(db, f.id, c))
                })
            })
            .collect();
        if drawable.is_empty() {
            eprintln!("skipped: no system face covers the titles");
        }
        for title in drawable {
            let before = fonts.system.db().faces().count();
            assert_eq!(missing(&mut fonts, title), 0, "{title}");
            let loaded = fonts.system.db().faces().count();
            assert_eq!(missing(&mut fonts, title), 0, "{title}");
            assert_eq!(fonts.system.db().faces().count(), loaded, "{title}");
            assert!(
                loaded < fonts.reserve.db.faces().count(),
                "{title}: {before}"
            );
        }
    }

    #[test]
    fn a_character_no_face_covers_is_looked_up_once() {
        let mut fonts = Fonts::system();
        missing(&mut fonts, "\u{10FFFE}");
        let lookups = fonts.reserve.found.len();
        missing(&mut fonts, "\u{10FFFE}");
        assert_eq!(fonts.reserve.found.len(), lookups);
    }

    #[test]
    fn spans_keep_the_text_and_join_equal_neighbours() {
        let other = Substitute {
            family: "Other".into(),
            weight: 400,
        };
        let known = |c: char| (!c.is_ascii()).then_some(&other);
        let parts: Vec<_> = spans("ab夜に c", known).collect();
        assert_eq!(parts, [("ab", None), ("夜に", Some(&other)), (" c", None)]);
        assert_eq!(spans("", known).count(), 0);
    }
}
