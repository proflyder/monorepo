use std::ops::Range;

use crate::text::{CHUNK_LINES, Interner, Query, Stems, words};

const DEFINITION_BONUS: f32 = 1.5;
const REPEATED_WORD: f32 = 0.25;
const MIN_DISTANCE: usize = 3;
const OTHER: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub line: u32,
    pub text: Range<usize>,
}

pub struct Lines<'a> {
    query: &'a Query,
    rarity: &'a [f32],
    stems: Stems,
    known: Interner,
    slots: Vec<u32>,
    word: Vec<u8>,
}

struct Line {
    number: usize,
    text: Range<usize>,
    slots: Range<usize>,
    is_definition: bool,
}

impl<'a> Lines<'a> {
    #[must_use]
    pub fn new(query: &'a Query, rarity: &'a [f32]) -> Self {
        Self {
            query,
            rarity,
            stems: Stems::new(),
            known: Interner::default(),
            slots: Vec::new(),
            word: Vec::new(),
        }
    }

    pub fn best(&mut self, text: &[u8], chunk_lines: &[u32], limit: usize) -> Vec<Place> {
        let mut found = Vec::new();
        let (lines, fallback) = self.matching(text, chunk_lines, &mut found);
        let mut covered = vec![false; self.query.terms().len()];
        let mut chosen: Vec<&Line> = Vec::new();
        while chosen.len() < limit {
            let mut best: Option<(f32, &Line)> = None;
            for line in &lines {
                if chosen
                    .iter()
                    .any(|other| other.number.abs_diff(line.number) < MIN_DISTANCE)
                {
                    continue;
                }
                let mut score = 0.0;
                for &slot in &found[line.slots.clone()] {
                    let share = if covered[slot] { REPEATED_WORD } else { 1.0 };
                    score += share * self.rarity.get(slot).copied().unwrap_or(0.0);
                }
                if line.is_definition {
                    score *= DEFINITION_BONUS;
                }
                if best.is_none_or(|(known, _)| score > known) {
                    best = Some((score, line));
                }
            }
            let Some((_, line)) = best else { break };
            for &slot in &found[line.slots.clone()] {
                covered[slot] = true;
            }
            chosen.push(line);
        }
        if chosen.is_empty() && limit > 0 {
            chosen.extend(fallback.as_ref());
        }
        chosen.sort_unstable_by_key(|line| line.number);
        chosen
            .into_iter()
            .map(|line| Place {
                line: line.number as u32 + 1,
                text: line.text.clone(),
            })
            .collect()
    }

    fn matching(
        &mut self,
        text: &[u8],
        chunk_lines: &[u32],
        found: &mut Vec<usize>,
    ) -> (Vec<Line>, Option<Line>) {
        let is_wanted = |number: usize| {
            chunk_lines
                .iter()
                .any(|&first| (first..first + CHUNK_LINES).contains(&(number as u32 + 1)))
        };
        let mut lines = Vec::new();
        let mut fallback: Option<Line> = None;
        let mut start = 0;
        for (number, raw) in text.split(|byte| *byte == b'\n').enumerate() {
            let range = start..start + raw.len();
            start = range.end + 1;
            if !is_wanted(number) || raw.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let first = found.len();
            self.find(raw, first, found);
            let line = Line {
                number,
                text: range,
                slots: first..found.len(),
                is_definition: is_definition(raw),
            };
            if !line.slots.is_empty() {
                lines.push(line);
            } else if fallback
                .as_ref()
                .is_none_or(|known| line.is_definition && !known.is_definition)
            {
                fallback = Some(line);
            }
        }
        (lines, fallback)
    }

    fn find(&mut self, line: &[u8], first: usize, found: &mut Vec<usize>) {
        let Self {
            query,
            stems,
            known,
            slots,
            word,
            ..
        } = self;
        words(line, word, |word| {
            let (id, is_new) = known.intern(word);
            if is_new {
                let stem = stems.stem(word);
                let slot = query.terms().iter().position(|term| **term == *stem);
                slots.push(slot.map_or(OTHER, |slot| slot as u32));
            }
            let slot = slots[id as usize];
            if slot != OTHER && !found[first..].contains(&(slot as usize)) {
                found.push(slot as usize);
            }
        });
        found[first..].sort_unstable();
    }
}

fn is_definition(line: &[u8]) -> bool {
    const MODIFIERS: [&[u8]; 19] = [
        b"pub",
        b"export",
        b"default",
        b"async",
        b"private",
        b"internal",
        b"public",
        b"protected",
        b"override",
        b"suspend",
        b"data",
        b"sealed",
        b"abstract",
        b"open",
        b"unsafe",
        b"inline",
        b"static",
        b"final",
        b"extern",
    ];
    const KEYWORDS: [&[u8]; 16] = [
        b"fn",
        b"struct",
        b"enum",
        b"trait",
        b"type",
        b"mod",
        b"fun",
        b"class",
        b"interface",
        b"object",
        b"function",
        b"def",
        b"const",
        b"val",
        b"message",
        b"service",
    ];
    let mut tokens = line
        .split(u8::is_ascii_whitespace)
        .filter(|token| !token.is_empty());
    let keyword = tokens.find(|token| !MODIFIERS.contains(token) && !token.starts_with(b"pub("));
    keyword.is_some_and(|keyword| KEYWORDS.contains(&keyword))
        && tokens
            .next()
            .and_then(|name| name.first())
            .is_some_and(|first| first.is_ascii_alphabetic() || matches!(first, b'_' | b'<'))
}
