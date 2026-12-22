use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use code_index_core::{Definition, Page, Query, Result, Segment, Source, Symbols, closest};

use crate::answer::{Answer, MAX_BYTES, can_halve, cut, numbered};
use crate::indexer::Work;
use crate::pages::Pages;
use crate::related::{self, Shown};
use crate::render::clean;
use crate::search::prepare;

const WHOLE_FILE: usize = 220;
const OUTLINE_BYTES: usize = 4000;
const OUTLINE_INDENT: usize = 4;
const OUTLINE_LINE: usize = 90;
const NAMESAKES: usize = 4;
const LINES_BEFORE: usize = 10;
const LINES_AFTER: usize = 31;
const MIN_PART: usize = 15;
const NEXT_BYTES: usize = 1500;
const NOTE_BYTES: usize = 400;
const RELATED_BYTES: usize = 3000;
const LISTED: usize = 8;
const NEXT: &str = "\nNot shown, output limit. Next: show";

pub struct Request {
    pub names: Vec<String>,
    pub root: PathBuf,
    pub here: PathBuf,
}

#[derive(Debug, Default)]
pub struct Shows {
    pub text: String,
    pub notes: Vec<String>,
    pub git_failure: Option<String>,
}

struct Piece {
    path: String,
    page: Arc<Page>,
    lines: Range<usize>,
    name: Option<String>,
}

enum Target {
    Pieces(Vec<Piece>),
    Outline(String, Arc<Page>),
    Note(String),
}

enum Place {
    Known(String),
    Several(Vec<String>),
    Unknown,
}

#[derive(Default)]
struct Printer {
    text: String,
    shown: Vec<Shown>,
    claimed: Vec<(String, Range<usize>)>,
    next: Vec<String>,
    notes: Vec<String>,
    has_shown: bool,
}

pub fn show(
    source: &Source,
    segment: Option<&Segment>,
    request: &Request,
) -> Result<(Shows, Work)> {
    let (delta, git_failure, work) = prepare(source, segment, &Query::default())?;
    let symbols = Symbols::new(source, segment, &delta);
    let mut finder = Finder {
        pages: Pages::new(&symbols),
        prefix: request
            .here
            .strip_prefix(&request.root)
            .map(slashed)
            .unwrap_or_default(),
        root: &request.root,
    };
    let mut printer = Printer::default();
    for name in &request.names {
        match finder.find(name)? {
            Target::Pieces(pieces) => {
                for piece in pieces {
                    printer.add(&piece);
                }
            }
            Target::Outline(path, page) => printer.outline(&path, &page),
            Target::Note(note) => printer.note(&note),
        }
    }
    let shows = printer.finish(&mut finder.pages)?;
    Ok((
        Shows {
            git_failure,
            ..shows
        },
        work,
    ))
}

fn slashed(path: &Path) -> String {
    let parts: Vec<_> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    parts.join("/")
}

fn normal(prefix: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = prefix.split('/').filter(|part| !part.is_empty()).collect();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::ParentDir => drop(parts.pop()?),
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

struct Finder<'a> {
    pages: Pages<'a>,
    prefix: String,
    root: &'a Path,
}

impl Finder<'_> {
    fn find(&mut self, wanted: &str) -> Result<Target> {
        if let Some((path, range)) = split_range(wanted)
            && let Some(target) = self.range(path, range)?
        {
            return Ok(target);
        }
        if let Place::Known(path) = self.place(wanted) {
            return self.file(path);
        }
        if let Some((path, name)) = wanted.split_once(':')
            && !name.starts_with(':')
            && !name.is_empty()
        {
            return self.name_in(path, name);
        }
        let last = wanted.rsplit(['.', ':', '#']).next().unwrap_or(wanted);
        let is_name = !wanted.contains('/') && !last.is_empty();
        if is_name && let Some(target) = self.name(wanted, last)? {
            return Ok(target);
        }
        self.missing(wanted, last)
    }

    fn place(&self, path: &str) -> Place {
        let symbols = self.pages.symbols;
        let path = Path::new(path)
            .strip_prefix(self.root)
            .map_or_else(|_| path.to_owned(), slashed);
        for prefix in ["", &self.prefix] {
            if let Some(path) = normal(prefix, &path)
                && symbols.has(&path)
            {
                return Place::Known(path);
            }
        }
        if !path.contains('.') && !path.contains('/') {
            return Place::Unknown;
        }
        let Some(path) = normal("", &path) else {
            return Place::Unknown;
        };
        let end = format!("/{path}");
        let mut found: Vec<String> = symbols
            .paths()
            .filter(|known| known.ends_with(&end))
            .map(str::to_owned)
            .collect();
        match found.len() {
            0 => Place::Unknown,
            1 => Place::Known(found.remove(0)),
            _ => Place::Several(found),
        }
    }

    fn range(&mut self, path: &str, (from, to): (usize, Option<usize>)) -> Result<Option<Target>> {
        let Place::Known(path) = self.place(path) else {
            return self.missing(path, path).map(Some);
        };
        let Some(page) = self.pages.get(&path)? else {
            return Ok(None);
        };
        let count = page.line_count();
        let to = to.map(|to| to.max(1));
        let (from, to) = match to {
            Some(to) if to < from => (to, Some(from)),
            _ => (from.max(1), to),
        };
        if from > count {
            return Ok(Some(Target::Note(format!(
                "{path}:{from}: the file has only {count} lines"
            ))));
        }
        let line = from - 1;
        let around = || {
            let start = line.saturating_sub(LINES_BEFORE);
            (start..(line + LINES_AFTER).min(count), None)
        };
        let enclosing = || {
            page.enclosing(line).map_or_else(around, |found| {
                (found.lines.clone(), Some(found.name.clone()))
            })
        };
        let (lines, name) = to.map_or_else(enclosing, |to| (line..to.min(count), None));
        Ok(Some(Target::Pieces(vec![Piece {
            path,
            page,
            lines,
            name,
        }])))
    }

    fn file(&mut self, path: String) -> Result<Target> {
        let Some(page) = self.pages.get(&path)? else {
            return Ok(Target::Note(format!("{path}: not readable as text")));
        };
        if page.line_count() > WHOLE_FILE && !page.definitions.is_empty() {
            return Ok(Target::Outline(path, page));
        }
        Ok(Target::Pieces(vec![Piece {
            path,
            lines: 0..page.line_count(),
            page,
            name: None,
        }]))
    }

    fn name_in(&mut self, path: &str, name: &str) -> Result<Target> {
        let paths = match self.place(path) {
            Place::Known(path) => vec![path],
            Place::Several(paths) => paths,
            Place::Unknown => {
                let last = name.rsplit(['.', ':']).next().unwrap_or(name);
                let mut files = self.pages.symbols.defining(last)?;
                files.retain(|known| known.contains(path));
                if files.is_empty() {
                    return self.missing(path, path);
                }
                files.into_iter().map(str::to_owned).collect()
            }
        };
        let last = name.rsplit(['.', ':']).next().unwrap_or(name);
        let pieces = self.pieces(&paths, name, last)?;
        if !pieces.is_empty() {
            return Ok(limited(name, pieces));
        }
        let path = paths.first().map_or(path, String::as_str);
        let page = self.pages.get(path)?;
        let known = page.iter().flat_map(|page| &page.definitions);
        let hint = closest(last, known.map(|found| found.name.as_str())).map_or_else(
            || format!("its outline or text: show {path}"),
            |name| format!("closest: {path}:{name}"),
        );
        Ok(Target::Note(format!(
            "{path}:{name}: no such definition; {hint}"
        )))
    }

    fn name(&mut self, wanted: &str, last: &str) -> Result<Option<Target>> {
        let files: Vec<String> = self
            .pages
            .symbols
            .defining(last)?
            .into_iter()
            .map(str::to_owned)
            .collect();
        let pieces = self.pieces(&files, wanted, last)?;
        Ok((!pieces.is_empty()).then(|| limited(wanted, pieces)))
    }

    fn pieces(&mut self, paths: &[String], wanted: &str, name: &str) -> Result<Vec<Piece>> {
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        self.pages.load(&refs)?;
        let owner = wanted[..wanted.len() - name.len()].trim_end_matches([':', '.', '#']);
        let owner = owner.rsplit([':', '.', '#']).next().unwrap_or_default();
        let mut found = Vec::new();
        for path in paths {
            let Some(page) = self.pages.get(path)? else {
                continue;
            };
            for definition in page.definitions.iter().filter(|found| found.name == name) {
                let is_owned = is_owned(path, &page, definition, owner);
                found.push((
                    is_owned,
                    definition.is_test || crate::search::kind_of(path) != crate::search::Kind::Code,
                    Piece {
                        path: path.clone(),
                        page: Arc::clone(&page),
                        lines: definition.lines.clone(),
                        name: Some(name.to_owned()),
                    },
                ));
            }
        }
        if found.iter().any(|(is_owned, _, _)| *is_owned) {
            found.retain(|(is_owned, _, _)| *is_owned);
        }
        found.sort_by_key(|(_, is_test, _)| *is_test);
        Ok(found.into_iter().map(|(_, _, piece)| piece).collect())
    }

    fn missing(&self, wanted: &str, name: &str) -> Result<Target> {
        let path = wanted.split(':').next().unwrap_or(wanted);
        if let Place::Several(paths) = self.place(path) {
            return Ok(Target::Note(format!(
                "{wanted}: several files match: {}",
                some(&paths)
            )));
        }
        let symbols = self.pages.symbols;
        for prefix in ["", &self.prefix] {
            if let Some(dir) = normal(prefix, path).filter(|dir| !dir.is_empty()) {
                let start = format!("{dir}/");
                let files: Vec<String> = symbols
                    .paths()
                    .filter(|known| known.starts_with(&start))
                    .map(str::to_owned)
                    .collect();
                if !files.is_empty() {
                    return Ok(Target::Note(format!(
                        "{wanted}: a directory with {} files: {}",
                        files.len(),
                        some(&files)
                    )));
                }
            }
        }
        let looks_like_path = path.contains('/') || path.contains('.') && !wanted.contains("::");
        let closest = if looks_like_path {
            symbols.closest_path(path).map(str::to_owned)
        } else {
            symbols.closest_name(name)?
        };
        Ok(Target::Note(closest.map_or_else(
            || format!("{wanted}: not found in the index; for exact text use rg"),
            |closest| format!("{wanted}: not found; closest: {closest}"),
        )))
    }
}

fn some(paths: &[String]) -> String {
    let more = paths.len().saturating_sub(LISTED);
    let list = paths[..paths.len().min(LISTED)].join("  ");
    if more > 0 {
        format!("{list}  +{more}")
    } else {
        list
    }
}

fn is_owned(path: &str, page: &Page, found: &Definition, owner: &str) -> bool {
    if owner.is_empty() {
        return false;
    }
    let mut parent = found.parent;
    while let Some(index) = parent {
        if page.definitions[index].name == owner {
            return true;
        }
        parent = page.definitions[index].parent;
    }
    path.split(['/', '.']).any(|part| part == owner)
}

fn split_range(wanted: &str) -> Option<(&str, (usize, Option<usize>))> {
    let (path, range) = wanted.rsplit_once(':')?;
    let (from, to) = match range.split_once('-') {
        Some((from, to)) => (from, Some(to.parse().ok()?)),
        None => (range, None),
    };
    Some((path, (from.parse().ok()?, to)))
}

fn limited(wanted: &str, mut pieces: Vec<Piece>) -> Target {
    if pieces.len() > NAMESAKES {
        let first_is_test = crate::search::kind_of(&pieces[0].path) != crate::search::Kind::Code;
        if !first_is_test {
            pieces.retain(|piece| crate::search::kind_of(&piece.path) == crate::search::Kind::Code);
        }
    }
    if pieces.len() > NAMESAKES * 2 {
        let places: Vec<String> = pieces
            .iter()
            .map(|piece| format!("{}:{}", piece.path, piece.lines.start + 1))
            .collect();
        return Target::Note(format!(
            "{wanted}: {} definitions, pick one: {}",
            places.len(),
            some(&places)
        ));
    }
    Target::Pieces(pieces)
}

impl Printer {
    fn room(&self) -> usize {
        MAX_BYTES.saturating_sub(self.text.len() + NEXT_BYTES)
    }

    fn note(&mut self, note: &str) {
        let note = cut(note.as_bytes(), NOTE_BYTES);
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    fn outline(&mut self, path: &str, page: &Page) {
        let mut text = format!(
            "\n== {} ({} lines), outline\n",
            clean(path),
            page.line_count()
        );
        let mut last = None;
        for found in &page.definitions {
            let raw = page.line(found.line);
            let indent = raw.iter().take_while(|byte| **byte == b' ').count();
            if indent > OUTLINE_INDENT || found.is_local {
                continue;
            }
            let line = format!(
                "{}-{} {}\n",
                found.line + 1,
                found.lines.end,
                cut(raw.trim_ascii(), OUTLINE_LINE)
            );
            if text.len() + line.len() > OUTLINE_BYTES.min(self.room()) {
                last = Some(found.line + 1);
                break;
            }
            text.push_str(&line);
        }
        if let Some(line) = last {
            self.next
                .push(format!("{path}:{line}-{}", page.line_count()));
        }
        if text.len() <= self.room() {
            self.has_shown = true;
            self.text.push_str(&text);
        }
    }

    fn add(&mut self, piece: &Piece) {
        for lines in self.unclaimed(&piece.path, piece.lines.clone()) {
            self.claimed.push((piece.path.clone(), lines.clone()));
            self.print(piece, lines);
        }
    }

    fn unclaimed(&self, path: &str, lines: Range<usize>) -> Vec<Range<usize>> {
        let mut free = vec![lines];
        for (_, taken) in self.claimed.iter().filter(|(known, _)| known == path) {
            free = free
                .into_iter()
                .flat_map(|part| {
                    [
                        part.start..part.end.min(taken.start),
                        part.start.max(taken.end)..part.end,
                    ]
                })
                .filter(|part| !part.is_empty())
                .collect();
        }
        free
    }

    fn print(&mut self, piece: &Piece, lines: Range<usize>) {
        let path = &piece.path;
        let halves = can_halve(&piece.page);
        let title = |end: usize| format!("\n== {}:{}-{end}\n", clean(path), lines.start + 1);
        let mut text = String::new();
        let room = self.room().saturating_sub(title(lines.end).len());
        let mut end = lines.start;
        while end < lines.end {
            let line = numbered(&piece.page, end..end + 1, halves);
            if text.len() + line.len() > room {
                break;
            }
            text.push_str(&line);
            end += 1;
        }
        if end < lines.end && end - lines.start < MIN_PART {
            end = lines.start;
        }
        if end > lines.start {
            self.has_shown = true;
            self.text.push_str(&title(end));
            self.text.push_str(&text);
            self.shown.push(Shown {
                path: path.clone(),
                lines: lines.start..end,
                name: piece.name.clone(),
                weight: 1.0,
            });
        }
        if end < lines.end {
            self.next.push(format!("{path}:{}-{}", end + 1, lines.end));
        }
    }

    fn finish(mut self, pages: &mut Pages<'_>) -> Result<Shows> {
        if !self.has_shown {
            return Ok(Shows {
                notes: self.notes,
                ..Shows::default()
            });
        }
        let mut tail = String::new();
        if !self.next.is_empty() {
            tail.push_str(NEXT);
            let mut left = self.next.len();
            for place in &self.next {
                let place = quoted(&clean(place));
                if tail.len() + place.len() + 32 > NEXT_BYTES {
                    break;
                }
                tail.push(' ');
                tail.push_str(&place);
                left -= 1;
            }
            tail.push('\n');
            if left > 0 {
                tail.extend([format!("+{left} more\n")]);
            }
        }
        let mut left = self.notes.len();
        for note in &self.notes {
            if self.text.len() + tail.len() + note.len() + 32 > MAX_BYTES {
                tail.extend([format!("+{left} more not found\n")]);
                break;
            }
            tail.push_str(if left == self.notes.len() { "\n" } else { "" });
            tail.push_str(note);
            tail.push('\n');
            left -= 1;
        }
        self.text.push_str(&tail);
        let mut answer = Answer::default();
        let room = MAX_BYTES.saturating_sub(self.text.len());
        related::add(pages, &self.shown, room.min(RELATED_BYTES), &mut answer)?;
        answer.print_related(&mut self.text);
        Ok(Shows {
            text: self.text.trim_start().to_owned(),
            ..Shows::default()
        })
    }
}

fn quoted(place: &str) -> String {
    let is_plain = |char: char| char.is_alphanumeric() || "/._-:@+,".contains(char);
    if place.chars().all(is_plain) {
        place.to_owned()
    } else {
        format!("'{}'", place.replace('\'', "'\\''"))
    }
}
