mod data;
mod line;
mod syntax;

use std::ops::Range;

use memchr::memchr_iter;

pub use line::Kind;
pub use syntax::Language;
pub(crate) use syntax::is_word;

use line::{definition, indent};
use syntax::Shape;

const BIG_BLOCK: usize = 70;
const MIN_MEMBER: usize = 3;
const WINDOW_LINES: usize = 25;
const WINDOW_STEP: usize = 20;
const MIN_GAP: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub kind: Kind,
    pub name: String,
    pub lines: Range<usize>,
    pub line: usize,
    pub parent: Option<usize>,
    pub is_local: bool,
    pub is_test: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub name: String,
    pub line: usize,
    pub lines: Range<usize>,
}

#[derive(Debug)]
pub struct Page {
    pub language: Language,
    pub definitions: Vec<Definition>,
    pub imports: Vec<Range<usize>>,
    text: Vec<u8>,
    shape: Shape,
    ends: Vec<usize>,
}

impl Page {
    #[must_use]
    pub fn new(path: &str, text: Vec<u8>) -> Self {
        let language = Language::of(path, &text);
        let mut ends: Vec<usize> = memchr_iter(b'\n', &text).collect();
        if ends.last().map_or(0, |end| end + 1) < text.len() {
            ends.push(text.len());
        }
        let mut page = Self {
            language,
            definitions: Vec::new(),
            imports: Vec::new(),
            shape: Shape::read(&text, language),
            text,
            ends,
        };
        match language {
            Language::Yaml => page.definitions = data::yaml(&page),
            Language::Toml => page.definitions = data::toml(&page),
            _ if language.has_names() => page.read_definitions(),
            _ => {}
        }
        page
    }

    #[must_use]
    pub const fn line_count(&self) -> usize {
        self.ends.len()
    }

    fn span(&self, lines: Range<usize>) -> Range<usize> {
        if lines.is_empty() {
            return 0..0;
        }
        let start = lines
            .start
            .checked_sub(1)
            .map_or(0, |line| self.ends[line] + 1);
        start..self.ends[lines.end - 1]
    }

    #[must_use]
    pub fn line(&self, line: usize) -> &[u8] {
        &self.text[self.span(line..line + 1)]
    }

    #[must_use]
    pub fn text(&self, lines: Range<usize>) -> &[u8] {
        &self.text[self.span(lines)]
    }

    #[must_use]
    pub fn code(&self, lines: Range<usize>) -> &[u8] {
        &self.shape.code[self.span(lines)]
    }

    fn is_blank(&self, line: usize) -> bool {
        self.line(line).iter().all(u8::is_ascii_whitespace)
    }

    fn depth(&self, line: usize) -> u32 {
        if self.shape.is_sound {
            self.shape.depths[line]
        } else {
            0
        }
    }

    fn is_in_text(&self, line: usize) -> bool {
        self.shape.is_sound && self.shape.in_text[line]
    }

    fn read_definitions(&mut self) {
        let mut found: Vec<Definition> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        let mut line = 0;
        while line < self.line_count() {
            let at = line;
            line += 1;
            if self.is_in_text(at) {
                continue;
            }
            if let Some(end) = self.import_end(at) {
                self.imports.push(at..end);
                line = end;
                continue;
            }
            while open.last().is_some_and(|&last| found[last].lines.end <= at) {
                open.pop();
            }
            let parent = open.last().copied();
            let container = parent.map(|parent| found[parent].kind);
            let Some(new) = definition(self.line(at), self.language, container) else {
                continue;
            };
            let is_direct = parent
                .is_none_or(|parent| self.depth(at) == self.depth(found[parent].line) + 1)
                || !self.shape.is_sound
                || self.language == Language::Python;
            if !is_direct && (new.kind == Kind::Value || container == Some(Kind::Value)) {
                continue;
            }
            let start = self.start_of(at);
            let is_test = parent.is_some_and(|parent| found[parent].is_test)
                || self.has_test_mark(start..at + 1)
                || new.kind == Kind::Scope && matches!(new.name, b"test" | b"tests");
            let is_local = parent
                .is_some_and(|parent| found[parent].is_local || !found[parent].kind.has_members());
            open.push(found.len());
            found.push(Definition {
                kind: new.kind,
                name: String::from_utf8_lossy(new.name).into_owned(),
                lines: start..self.end_of(at),
                line: at,
                parent,
                is_local,
                is_test,
            });
        }
        self.definitions = found;
    }

    fn has_test_mark(&self, lines: Range<usize>) -> bool {
        self.language == Language::Rust
            && lines.into_iter().any(|line| {
                let line = self.line(line).trim_ascii_start();
                line.starts_with(b"#[cfg(test)]")
                    || line.starts_with(b"#[test]")
                    || line.starts_with(b"#[tokio::test")
            })
    }

    fn import_end(&self, line: usize) -> Option<usize> {
        let starts: &[&[u8]] = match self.language {
            Language::Rust => &[b"use ", b"pub use ", b"pub(crate) use ", b"pub(super) use "],
            Language::Kotlin => &[b"import ", b"package "],
            Language::Script => &[b"import ", b"import{", b"export * ", b"export {"],
            Language::Python => &[b"import ", b"from "],
            Language::C => &[b"#include"],
            Language::Proto => &[b"import ", b"package ", b"syntax "],
            _ => return None,
        };
        let text = self.line(line).trim_ascii_start();
        if !starts.iter().any(|start| text.starts_with(start)) {
            return None;
        }
        let depth = self.depth(line);
        let end = (line + 1..self.line_count()).find(|next| self.depth(*next) <= depth);
        Some(end.unwrap_or(self.line_count()))
    }

    fn start_of(&self, line: usize) -> usize {
        let base = indent(self.line(line));
        let mut start = line;
        while start > 0 {
            let mut above = start - 1;
            while above > 0 && (self.depth(above) > self.depth(line) || self.is_in_text(above)) {
                above -= 1;
            }
            let text = self.line(above);
            let is_same = indent(text) == base || text.trim_ascii().starts_with(b"*");
            let text = text.trim_ascii();
            let is_mark = text.starts_with(b"#[")
                || text.starts_with(b"@") && self.language != Language::Shell
                || self.language.is_comment(text);
            let is_whole =
                above + 1 == start || !self.language.is_comment(text) || text.starts_with(b"/*");
            let has_own_definition = is_mark
                && text.starts_with(b"@")
                && definition(self.line(above), self.language, Some(Kind::Type)).is_some();
            if !is_same || !is_mark || !is_whole || has_own_definition {
                break;
            }
            start = above;
        }
        start
    }

    fn end_of(&self, line: usize) -> usize {
        let base = indent(self.line(line));
        let depth = self.depth(line);
        let mut end = line + 1;
        if self.language == Language::Shell {
            return self.shell_end(line);
        }
        for next in line + 1..self.line_count() {
            if self.is_in_text(next) || self.depth(next) > depth {
                end = next + 1;
                continue;
            }
            if self.is_blank(next) {
                continue;
            }
            let text = self.line(next).trim_ascii();
            let inner = indent(self.line(next));
            let goes_on = continues(text);
            if self.shape.is_sound && self.language != Language::Python {
                let is_accessor = self.language == Language::Kotlin && inner > base;
                if self.is_closed(end - 1) && !goes_on && !is_accessor {
                    break;
                }
                if inner <= base && !goes_on && !starts_body(text) {
                    break;
                }
                end = next + 1;
                continue;
            }
            if inner < base || inner == base && !goes_on && !starts_body(text) && !closes(text) {
                break;
            }
            end = next + 1;
            if inner == base && text.starts_with(b"}") && !text.ends_with(b"{") {
                break;
            }
        }
        end
    }

    fn shell_end(&self, line: usize) -> usize {
        let base = indent(self.line(line));
        let text = self.line(line).trim_ascii();
        let next = (line + 1..self.line_count()).find(|next| !self.is_blank(*next));
        let opens = matches!(text.last(), Some(b'{' | b'('))
            || text.ends_with(b")")
                && next.is_some_and(|next| self.line(next).trim_ascii().starts_with(b"{"));
        if !opens {
            return line + 1;
        }
        let mut document: Option<&[u8]> = None;
        for next in line + 1..self.line_count() {
            let raw = self.line(next);
            if let Some(end) = document {
                if raw.trim_ascii() == end {
                    document = None;
                }
                continue;
            }
            document = heredoc_end(raw);
            let closes = matches!(raw.get(base), Some(b'}' | b')'))
                && raw.get(base + 1).is_none_or(|byte| !is_word(*byte));
            if indent(raw) == base && closes {
                return next + 1;
            }
        }
        line + 1
    }

    fn is_closed(&self, line: usize) -> bool {
        let code = self.code(line..line + 1).trim_ascii_end();
        matches!(code.last(), Some(b'}' | b';'))
    }

    #[must_use]
    pub fn enclosing(&self, line: usize) -> Option<&Definition> {
        self.definitions
            .iter()
            .filter(|definition| definition.lines.contains(&line))
            .min_by_key(|definition| definition.lines.len())
    }

    #[must_use]
    pub fn blocks(&self) -> Vec<Block> {
        let mut blocks = Vec::new();
        let mut covered = vec![false; self.line_count()];
        let mut open_until = 0;
        for (index, found) in self.definitions.iter().enumerate() {
            if found.is_test {
                covered[found.lines.clone()].fill(true);
                continue;
            }
            if found.lines.start < open_until && found.line < open_until {
                continue;
            }
            let block = |lines| Block {
                name: found.name.clone(),
                line: found.line,
                lines,
            };
            if let Some(first) = self.split_at(index) {
                let header = found.lines.start..first;
                if header.len() >= MIN_MEMBER {
                    covered[header.clone()].fill(true);
                    blocks.push(block(header));
                }
                continue;
            }
            open_until = found.lines.end;
            covered[found.lines.clone()].fill(true);
            blocks.push(block(found.lines.clone()));
        }
        if blocks.len() < 2 {
            let is_test = |line: usize| {
                self.definitions
                    .iter()
                    .any(|found| found.is_test && found.lines.contains(&line))
            };
            let end = (0..self.line_count()).find(|line| is_test(*line));
            return windows(0..end.unwrap_or(self.line_count())).collect();
        }
        if !matches!(
            self.language,
            Language::Rust | Language::Kotlin | Language::Proto | Language::C
        ) {
            self.add_gaps(&covered, &mut blocks);
        }
        blocks.sort_by_key(|block| block.lines.start);
        blocks
    }

    fn split_at(&self, index: usize) -> Option<usize> {
        let found = &self.definitions[index];
        if found.lines.len() <= BIG_BLOCK {
            return None;
        }
        let members = self.definitions[index + 1..]
            .iter()
            .take_while(|member| member.line < found.lines.end)
            .filter(|member| member.parent == Some(index) && member.lines.len() >= MIN_MEMBER);
        let first = members.clone().next()?.lines.start;
        let inside: usize = members.map(|member| member.lines.len()).sum();
        let is_container = found.kind.has_members() || found.kind == Kind::Section;
        (is_container || inside * 2 > found.lines.len()).then_some(first)
    }

    fn add_gaps(&self, covered: &[bool], blocks: &mut Vec<Block>) {
        let is_import = |line: usize| self.imports.iter().any(|import| import.contains(&line));
        let mut start = 0;
        while start < covered.len() {
            if covered[start] || self.is_blank(start) || is_import(start) {
                start += 1;
                continue;
            }
            let end = (start..covered.len())
                .find(|line| covered[*line] || is_import(*line))
                .unwrap_or(covered.len());
            if (start..end).filter(|line| !self.is_blank(*line)).count() >= MIN_GAP {
                blocks.extend(windows(start..end));
            }
            start = end;
        }
    }
}

fn windows(lines: Range<usize>) -> impl Iterator<Item = Block> {
    let Range { start, end } = lines;
    (start..end)
        .step_by(WINDOW_STEP)
        .filter(move |first| *first == start || first + (WINDOW_LINES - WINDOW_STEP) < end)
        .map(move |first| Block {
            name: String::new(),
            line: first,
            lines: first..(first + WINDOW_LINES).min(end),
        })
}

fn heredoc_end(line: &[u8]) -> Option<&[u8]> {
    let at = memchr::memmem::find(line, b"<<")?;
    let rest = &line[at + 2..];
    let rest = rest.strip_prefix(b"-").unwrap_or(rest).trim_ascii_start();
    let is_quote = |byte: &u8| matches!(byte, b'\'' | b'"' | b'\\');
    let rest = &rest[usize::from(rest.first().is_some_and(is_quote))..];
    let length = rest.iter().take_while(|byte| is_word(**byte)).count();
    let is_word_first = rest.first().is_some_and(|byte| !byte.is_ascii_digit());
    (length > 0 && is_word_first).then_some(&rest[..length])
}

fn continues(line: &[u8]) -> bool {
    let word = &line[..line
        .iter()
        .position(|byte| !is_word(*byte))
        .unwrap_or(line.len())];
    matches!(word, b"else" | b"catch" | b"finally")
        || line.starts_with(b".") && !line.starts_with(b"..")
        || line.starts_with(b"?")
}

fn starts_body(line: &[u8]) -> bool {
    line == b"where"
        || line.starts_with(b"where ")
        || matches!(line.first(), Some(b'{' | b':' | b'=' | b'|' | b'&'))
        || line.starts_with(b"->")
}

fn closes(line: &[u8]) -> bool {
    matches!(line.first(), Some(b')' | b']' | b'}' | b'>'))
        || line.starts_with(b"\"\"\"")
        || line.starts_with(b"'''")
}

pub(crate) fn names(path: &str, text: &[u8], mut emit: impl FnMut(usize, &[u8])) {
    let language = Language::of(path, text);
    if !language.has_names() {
        return;
    }
    let mut open: Vec<(usize, Kind)> = Vec::new();
    let mut start = 0;
    for (number, end) in memchr_iter(b'\n', text).chain([text.len()]).enumerate() {
        let line = &text[start..end];
        start = (end + 1).min(text.len());
        let depth = indent(line);
        if depth == line.len() {
            continue;
        }
        while open.last().is_some_and(|(outer, _)| *outer >= depth) {
            open.pop();
        }
        let container = open.last().map(|(_, kind)| *kind);
        if let Some(found) = definition(line, language, container) {
            if found.kind != Kind::Scope && !found.name.is_empty() {
                emit(number, found.name);
            }
            open.push((depth, found.kind));
        }
    }
}
