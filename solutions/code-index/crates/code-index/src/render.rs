use std::path::Path;

use serde::Serialize;

use crate::search::{Found, Kind, MAX_DOCUMENTS, MAX_TESTS, Match};

pub const MAX_BYTES: usize = 4096;
pub const MAX_LINE: usize = 160;
const MIN_CODE: usize = 5;
const SCHEMA_VERSION: u32 = 1;
const CUT: &str =
    "Output cut at 4 KB. To narrow it, add rarer words, use --path <glob> or a smaller --limit.\n";
pub const NOTHING: &str =
    "Nothing found. Try other words for the same thing, a wider --path, or rg for exact text.\n";

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u32,
    project: &'a str,
    root: &'a str,
    results: &'a [Found],
    truncated: bool,
}

pub fn clean(text: &str) -> String {
    text.chars().filter_map(visible).collect()
}

pub fn clean_line(line: &[u8]) -> String {
    let line = line.trim_ascii();
    let head = &line[..line.len().min((MAX_LINE + 1) * 16)];
    let head = String::from_utf8_lossy(head);
    let mut chars = head.chars().filter_map(visible);
    let mut text: String = chars.by_ref().take(MAX_LINE).collect();
    if chars.next().is_some() || head.len() < line.len() {
        text = shorten(&text, MAX_LINE - 1) + "\u{2026}";
    }
    text.trim().to_owned()
}

pub fn visible(char: char) -> Option<char> {
    match char {
        '\t' => Some(' '),
        '\u{ad}'
        | '\u{61c}'
        | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{feff}'
        | '\u{e0000}'..='\u{e007f}' => None,
        _ if char.is_control() => None,
        _ => Some(char),
    }
}

fn shorten(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub fn text(found: Vec<Found>) -> String {
    if found.is_empty() {
        return NOTHING.to_owned();
    }
    let (found, is_cut) = fit(found, MAX_BYTES - CUT.len(), text_of);
    let mut output = text_of(&found);
    if is_cut {
        output.push_str(CUT);
    }
    output
}

pub fn json(project: &str, root: &Path, mut found: Vec<Found>) -> String {
    let root = clean(&root.to_string_lossy());
    for file in &mut found {
        file.path = clean(&file.path);
    }
    let print = |results: &[Found], truncated| {
        let report = Report {
            schema_version: SCHEMA_VERSION,
            project,
            root: &root,
            results,
            truncated,
        };
        serde_json::to_string(&report).unwrap_or_default() + "\n"
    };
    let (found, is_cut) = fit(found, MAX_BYTES, |found| print(found, false));
    print(&found, is_cut)
}

fn fit(
    mut found: Vec<Found>,
    most: usize,
    print: impl Fn(&[Found]) -> String,
) -> (Vec<Found>, bool) {
    let mut is_cut = false;
    while !found.is_empty() && print(&found).len() > most {
        is_cut = true;
        if let Some(file) = found.iter_mut().rfind(|file| file.matches.len() > 1) {
            file.matches.truncate(1);
            continue;
        }
        let kind = kind_to_cut(&found);
        if let Some(last) = found.iter().rposition(|file| file.kind == kind) {
            found.remove(last);
        }
    }
    (found, is_cut)
}

fn kind_to_cut(found: &[Found]) -> Kind {
    let count = |kind| found.iter().filter(|file| file.kind == kind).count();
    let [code, tests, documents] = [Kind::Code, Kind::Test, Kind::Document].map(count);
    if tests <= MAX_TESTS && documents <= MAX_DOCUMENTS && code > MIN_CODE || tests + documents == 0
    {
        Kind::Code
    } else if documents.saturating_sub(MAX_DOCUMENTS) >= tests.saturating_sub(MAX_TESTS)
        && documents > 0
    {
        Kind::Document
    } else {
        Kind::Test
    }
}

fn text_of(found: &[Found]) -> String {
    let mut output = String::new();
    let mut previous = Kind::Code;
    for file in found {
        if file.kind != previous {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(match file.kind {
                Kind::Code => "Code:\n",
                Kind::Test => "Tests:\n",
                Kind::Document => "Documents:\n",
            });
            previous = file.kind;
        }
        let path = clean(&file.path);
        if file.matches.is_empty() {
            output.push_str(&path);
            output.push('\n');
        }
        let mut matches: Vec<&Match> = file.matches.iter().collect();
        matches.sort_unstable_by_key(|place| place.line);
        for Match { line, text } in matches {
            output.push_str(&fit_line(&format!("{path}:{line}:"), text));
            output.push('\n');
        }
    }
    output
}

fn fit_line(place: &str, text: &str) -> String {
    let room = MAX_LINE.saturating_sub(place.chars().count() + 1);
    if text.is_empty() || room < 2 {
        place.trim_end_matches(':').to_owned()
    } else if text.chars().count() <= room {
        format!("{place} {text}")
    } else {
        format!("{place} {}\u{2026}", shorten(text, room - 1).trim_end())
    }
}
