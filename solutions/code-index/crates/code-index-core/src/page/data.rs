use super::line::{Kind, indent};
use super::{Definition, MIN_MEMBER, Page};

pub(super) fn toml(page: &Page) -> Vec<Definition> {
    let heads: Vec<usize> = (0..page.line_count())
        .filter(|line| is_table(page.line(*line)))
        .collect();
    let ends = heads.iter().skip(1).copied().chain([page.line_count()]);
    heads
        .iter()
        .zip(ends)
        .map(|(&line, next)| {
            let name = page.line(line).trim_ascii();
            let name = name.split(|byte| *byte == b'#').next().unwrap_or_default();
            let name = String::from_utf8_lossy(name);
            let name = name.trim().trim_matches(['[', ']']);
            let start = page.start_of(line);
            section(
                name.to_owned(),
                start..trim(page, line + 1, next),
                line,
                None,
            )
        })
        .collect()
}

fn is_table(line: &[u8]) -> bool {
    let line = line.trim_ascii_end();
    let head = line.split(|byte| *byte == b'#').next().unwrap_or_default();
    let head = head.trim_ascii_end();
    head.starts_with(b"[")
        && head.ends_with(b"]")
        && !head.iter().any(|byte| matches!(byte, b',' | b'='))
}

pub(super) fn yaml(page: &Page) -> Vec<Definition> {
    let mut found: Vec<Definition> = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new();
    let is_break = |line: usize| page.line(line).trim_ascii_end() == b"---";
    let breaks: Vec<usize> = (0..page.line_count())
        .filter(|line| is_break(*line))
        .collect();
    let has_documents = breaks
        .iter()
        .any(|line| *line > 0 && *line + 1 < page.line_count());
    let mut document = None;
    let mut scalar: Option<usize> = None;
    for line in 0..page.line_count() {
        let raw = page.line(line);
        let depth = indent(raw);
        let text = raw[depth..].trim_ascii_end();
        if text.is_empty() {
            continue;
        }
        if scalar.is_some_and(|outer| depth > outer) {
            continue;
        }
        scalar = None;
        if has_documents && (is_break(line) || document.is_none()) {
            let start = if is_break(line) { line + 1 } else { line };
            let end = breaks.iter().copied().find(|next| *next > line);
            let end = trim(page, start, end.unwrap_or(page.line_count()));
            open.clear();
            if start < end {
                document = Some(found.len());
                let name = document_name(page, start..end);
                found.push(section(name, start..end, start, None));
            }
            if is_break(line) {
                continue;
            }
        }
        if text.starts_with(b"#") {
            continue;
        }
        if [b"|".as_slice(), b"|-", b"|+", b">", b">-", b">+"]
            .iter()
            .any(|mark| text.ends_with(mark))
        {
            scalar = Some(depth);
        }
        while open.last().is_some_and(|(outer, _)| *outer >= depth) {
            open.pop();
        }
        let Some(name) = entry_name(text) else {
            continue;
        };
        let end = section_end(page, line, depth, text.starts_with(b"- "));
        let parent = open.last().map(|(_, index)| *index).or(document);
        if end - line >= MIN_MEMBER || parent.is_none() {
            open.push((depth, found.len()));
            found.push(section(name, page.start_of(line)..end, line, parent));
        }
    }
    found
}

fn section_end(page: &Page, line: usize, depth: usize, is_item: bool) -> usize {
    let next = (line + 1..page.line_count()).find(|next| {
        let raw = page.line(*next);
        let inner = indent(raw);
        let text = raw[inner..].trim_ascii_end();
        !text.is_empty()
            && !text.starts_with(b"#")
            && (inner < depth || inner == depth && (is_item || !text.starts_with(b"- ")))
    });
    trim(page, line + 1, next.unwrap_or(page.line_count()))
}

fn trim(page: &Page, from: usize, mut end: usize) -> usize {
    while end > from && (page.is_blank(end - 1) || page.line(end - 1).starts_with(b"#")) {
        end -= 1;
    }
    end.max(from)
}

fn entry_name(text: &[u8]) -> Option<String> {
    let (text, is_item) = text
        .strip_prefix(b"- ")
        .map_or((text, false), |rest| (rest.trim_ascii_start(), true));
    let colon = text
        .iter()
        .enumerate()
        .position(|(at, byte)| *byte == b':' && matches!(text.get(at + 1), None | Some(b' ')))?;
    let key = text[..colon].trim_ascii();
    let value = text[colon + 1..].trim_ascii();
    let name = if is_item && !value.is_empty() {
        value
    } else {
        key
    };
    let name = String::from_utf8_lossy(name);
    let name: String = name.trim_matches(['"', '\'']).chars().take(60).collect();
    (!name.is_empty()).then_some(name)
}

fn document_name(page: &Page, lines: std::ops::Range<usize>) -> String {
    let value = |start: &[u8]| {
        lines.clone().find_map(|line| {
            let value = page.line(line).strip_prefix(start)?;
            Some(String::from_utf8_lossy(value).trim().to_owned())
        })
    };
    [value(b"kind: "), value(b"  name: ")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

const fn section(
    name: String,
    lines: std::ops::Range<usize>,
    line: usize,
    parent: Option<usize>,
) -> Definition {
    Definition {
        kind: Kind::Section,
        name,
        lines,
        line,
        parent,
        is_local: false,
        is_test: false,
    }
}
