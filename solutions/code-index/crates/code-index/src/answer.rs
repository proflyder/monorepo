use std::path::Path;

use code_index_core::Page;
use serde::Serialize;

use crate::render::{clean, visible};

pub const MAX_BYTES: usize = 21_000;
pub const MAX_LINE: usize = 190;
const MAX_OUTLINE: usize = 700;
const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Answer {
    pub files: Vec<FilePart>,
    pub definitions: Vec<DefinitionLine>,
    pub uses: Vec<Use>,
    pub other_files: Vec<String>,
    pub tests: Vec<String>,
    pub documents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilePart {
    pub path: String,
    pub lines: usize,
    pub blocks: Vec<BlockText>,
    pub outline: Vec<OutlineItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockText {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutlineItem {
    pub name: String,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DefinitionLine {
    pub path: String,
    pub from: usize,
    pub to: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Use {
    pub name: String,
    pub places: Vec<Places>,
    pub more_files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Places {
    pub path: String,
    pub lines: Vec<usize>,
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u32,
    project: &'a str,
    root: &'a str,
    #[serde(flatten)]
    answer: &'a Answer,
}

pub fn numbered(page: &Page, lines: std::ops::Range<usize>, halves: bool) -> String {
    let mut output = String::new();
    for line in lines {
        let text = page.line(line).trim_ascii_end();
        if text.is_empty() {
            continue;
        }
        let spaces = text.iter().take_while(|byte| **byte == b' ').count();
        let skipped = if halves { spaces / 4 * 2 } else { 0 };
        output.push_str(&(line + 1).to_string());
        output.push(' ');
        output.push_str(&cut(&text[skipped..], MAX_LINE));
        output.push('\n');
    }
    output
}

pub fn can_halve(page: &Page) -> bool {
    !(0..page.line_count()).any(|line| {
        let text = page.line(line);
        let spaces = text.iter().take_while(|byte| **byte == b' ').count();
        matches!(spaces, 2 | 6) && spaces < text.len() && text[spaces] != b'*'
    })
}

pub fn cut(line: &[u8], most: usize) -> String {
    let head = &line[..line.len().min(most * 16)];
    let head = String::from_utf8_lossy(head);
    let mut chars = head.chars().filter_map(visible);
    let mut text: String = chars.by_ref().take(most).collect();
    if chars.next().is_some() || head.len() < line.len() {
        text.pop();
        text.push('\u{2026}');
    }
    text
}

impl OutlineItem {
    fn text(&self) -> String {
        if self.to > self.from {
            format!("{} {}-{}", self.name, self.from, self.to)
        } else {
            format!("{} {}", self.name, self.from)
        }
    }
}

impl FilePart {
    pub fn trim_outline(&mut self) {
        let mut size = 0;
        self.outline.retain(|item| {
            size += item.text().len() + 2;
            size <= MAX_OUTLINE
        });
    }

    fn print(&self, output: &mut String) {
        output.extend([format!("\n== {} ({} lines)\n", self.path, self.lines)]);
        let mut last = None;
        for block in &self.blocks {
            if last.is_some_and(|last| block.from > last + 1) {
                output.push_str("...\n");
            }
            output.push_str(&block.text);
            last = Some(block.to);
        }
        if !self.outline.is_empty() {
            let items: Vec<String> = self.outline.iter().map(OutlineItem::text).collect();
            output.extend([format!("also in this file: {}\n", items.join(", "))]);
        }
    }
}

impl DefinitionLine {
    pub fn print(&self) -> String {
        let to = if self.to > self.from {
            format!("-{}", self.to)
        } else {
            String::new()
        };
        format!("{}:{}{to} {}\n", self.path, self.from, self.text)
    }
}

impl Use {
    pub fn print(&self) -> String {
        let places: Vec<String> = self
            .places
            .iter()
            .map(|place| {
                let lines: Vec<String> = place.lines.iter().map(usize::to_string).collect();
                format!("{}:{}", place.path, lines.join(","))
            })
            .collect();
        let more = match self.more_files {
            0 => String::new(),
            more => format!("  +{more} files"),
        };
        format!("{}: {}{more}\n", self.name, places.join("  "))
    }
}

impl Answer {
    pub fn print(&self) -> String {
        let mut output = String::new();
        for file in &self.files {
            file.print(&mut output);
        }
        self.print_related(&mut output);
        for (title, paths) in [
            ("Other files", &self.other_files),
            ("Tests", &self.tests),
            ("Documents", &self.documents),
        ] {
            if !paths.is_empty() {
                output.extend([format!("\n{title}: {}\n", paths.join("  "))]);
            }
        }
        output.trim_start().to_owned()
    }

    pub fn print_related(&self, output: &mut String) {
        if !self.definitions.is_empty() {
            output.push_str("\nDefined elsewhere, used above:\n");
            output.extend(self.definitions.iter().map(DefinitionLine::print));
        }
        if !self.uses.is_empty() {
            output.push_str("\nUsed at:\n");
            output.extend(self.uses.iter().map(Use::print));
        }
    }

    pub fn json(&self, project: &str, root: &Path) -> String {
        let root = clean(&root.to_string_lossy());
        let report = Report {
            schema_version: SCHEMA_VERSION,
            project,
            root: &root,
            answer: self,
        };
        serde_json::to_string(&report).unwrap_or_default() + "\n"
    }

    pub fn shrink(&mut self) -> bool {
        if self.uses.pop().is_some()
            || self.definitions.pop().is_some()
            || self.other_files.pop().is_some()
            || self.documents.pop().is_some()
            || self.tests.pop().is_some()
        {
            return true;
        }
        let Some(file) = self.files.last_mut() else {
            return false;
        };
        if file.outline.pop().is_none() && file.blocks.pop().is_none() {
            self.files.pop();
        }
        true
    }
}
