use std::borrow::Cow;
use std::hash::Hasher;

use hashbrown::HashTable;
use rust_stemmers::{Algorithm, Stemmer};
use xxhash_rust::xxh3::xxh3_64;

pub const VERSION: u32 = 1;
pub const CHUNK_LINES: u32 = 120;
pub const CHUNK_STEP: u32 = 100;

const STRIPE_LINES: u32 = 20;
const CHUNK_STRIPES: usize = (CHUNK_LINES / STRIPE_LINES) as usize;
const STEP_STRIPES: usize = (CHUNK_STEP / STRIPE_LINES) as usize;
const MIN_CHARS: u32 = 2;
const MAX_CHARS: u32 = 40;

const STOP_WORDS: &[&str] = &[
    "an",
    "the",
    "to",
    "of",
    "in",
    "on",
    "and",
    "for",
    "with",
    "from",
    "by",
    "at",
    "as",
    "is",
    "its",
    "it",
    "one",
    "not",
    "into",
    "per",
    "every",
    "after",
    "before",
    "all",
    "no",
    "or",
    "when",
    "only",
    "up",
    "out",
    "over",
    "how",
    "what",
    "where",
    "which",
    "who",
    "why",
    "does",
    "do",
    "are",
    "was",
    "be",
    "this",
    "that",
    "во",
    "на",
    "со",
    "ко",
    "по",
    "из",
    "за",
    "от",
    "до",
    "для",
    "об",
    "при",
    "не",
    "ни",
    "но",
    "или",
    "же",
    "ли",
    "бы",
    "что",
    "как",
    "где",
    "когда",
    "кто",
    "какой",
    "какая",
    "какое",
    "какие",
    "который",
    "которая",
    "которое",
    "которые",
    "почему",
    "зачем",
    "куда",
    "откуда",
    "это",
    "этот",
    "эта",
    "эти",
    "тот",
    "та",
    "то",
    "те",
    "его",
    "ее",
    "их",
    "он",
    "она",
    "оно",
    "они",
    "все",
    "всех",
    "каждый",
    "каждая",
    "каждое",
    "только",
    "уже",
    "еще",
    "если",
    "чтобы",
    "между",
    "через",
    "после",
    "перед",
    "над",
    "под",
    "есть",
    "быть",
    "был",
    "была",
    "было",
    "были",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Break,
    Lower,
    Upper,
    Digit,
}

#[inline]
fn class_at(text: &[u8], at: usize) -> (Class, char, usize) {
    let Some(&byte) = text.get(at) else {
        return (Class::Break, ' ', 1);
    };
    if byte.is_ascii() {
        let class = match byte {
            b'a'..=b'z' => Class::Lower,
            b'A'..=b'Z' => Class::Upper,
            b'0'..=b'9' => Class::Digit,
            _ => Class::Break,
        };
        return (class, char::from(byte), 1);
    }
    wide_class(text, at)
}

#[cold]
fn wide_class(text: &[u8], at: usize) -> (Class, char, usize) {
    let width = match text[at] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return (Class::Break, ' ', 1),
    };
    let decoded = text
        .get(at..at + width)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|part| part.chars().next());
    let Some(char) = decoded else {
        return (Class::Break, ' ', 1);
    };
    let class = if char.is_uppercase() {
        Class::Upper
    } else if char.is_alphabetic() {
        Class::Lower
    } else if char.is_numeric() {
        Class::Digit
    } else {
        Class::Break
    };
    (class, char, width)
}

fn push_lower(word: &mut Vec<u8>, char: char) {
    if char.is_ascii() {
        word.push(char.to_ascii_lowercase() as u8);
        return;
    }
    let mut bytes = [0; 4];
    for lower in char.to_lowercase() {
        let lower = if lower == '\u{451}' { '\u{435}' } else { lower };
        word.extend_from_slice(lower.encode_utf8(&mut bytes).as_bytes());
    }
}

pub(crate) fn words(text: &[u8], word: &mut Vec<u8>, mut emit: impl FnMut(&[u8])) {
    let mut previous = Class::Break;
    let mut chars = 0;
    let mut at = 0;
    word.clear();
    while at < text.len() {
        let (class, char, width) = class_at(text, at);
        let starts = class == Class::Upper
            && match previous {
                Class::Lower | Class::Digit => true,
                Class::Upper => class_at(text, at + width).0 == Class::Lower,
                Class::Break => false,
            };
        if class == Class::Break || starts {
            if (MIN_CHARS..=MAX_CHARS).contains(&chars) {
                emit(word);
            }
            word.clear();
            chars = 0;
        }
        if class != Class::Break {
            if chars < MAX_CHARS {
                push_lower(word, char);
            }
            chars += 1;
        }
        previous = class;
        at += width;
    }
    if (MIN_CHARS..=MAX_CHARS).contains(&chars) {
        emit(word);
    }
    word.clear();
}

pub(crate) struct Stems {
    english: Stemmer,
    russian: Stemmer,
}

impl Stems {
    pub(crate) fn new() -> Self {
        Self {
            english: Stemmer::create(Algorithm::English),
            russian: Stemmer::create(Algorithm::Russian),
        }
    }

    pub(crate) fn stem<'a>(&self, word: &'a [u8]) -> Cow<'a, [u8]> {
        let Ok(text) = std::str::from_utf8(word) else {
            return Cow::Borrowed(word);
        };
        let stem = if word.is_ascii() {
            self.english.stem(text)
        } else if text.chars().all(|c| matches!(c, '\u{430}'..='\u{44f}')) {
            self.russian.stem(text)
        } else {
            return Cow::Borrowed(word);
        };
        match stem {
            Cow::Borrowed(stem) => Cow::Borrowed(stem.as_bytes()),
            Cow::Owned(stem) => Cow::Owned(stem.into_bytes()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Interner {
    bytes: Vec<u8>,
    ends: Vec<u32>,
    table: HashTable<u32>,
}

impl Interner {
    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn get(&self, id: u32) -> &[u8] {
        slice(&self.bytes, &self.ends, id)
    }

    pub(crate) fn intern(&mut self, key: &[u8]) -> (u32, bool) {
        let Self { bytes, ends, table } = self;
        let hash = xxh3_64(key);
        if let Some(&id) = table.find(hash, |&id| slice(bytes, ends, id) == key) {
            return (id, false);
        }
        let id = ends.len() as u32;
        bytes.extend_from_slice(key);
        ends.push(bytes.len() as u32);
        table.insert_unique(hash, id, |&id| xxh3_64(slice(bytes, ends, id)));
        (id, true)
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
        self.table.clear();
    }
}

fn slice<'a>(bytes: &'a [u8], ends: &[u32], id: u32) -> &'a [u8] {
    let id = id as usize;
    let start = if id == 0 { 0 } else { ends[id - 1] as usize };
    &bytes[start..ends[id] as usize]
}

pub(crate) struct Chunk<'a> {
    pub(crate) path: &'a [u32],
    pub(crate) body: &'a [u32],
}

impl Chunk<'_> {
    pub(crate) const fn len(&self) -> u32 {
        self.body.len() as u32
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Code(u32);

impl Code {
    pub(crate) const ONCE: Self = Self(2);

    pub(crate) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) const fn count(self) -> u32 {
        self.0 >> 1
    }

    pub(crate) const fn is_in_path(self) -> bool {
        self.0 & 1 == 1
    }

    pub(crate) const fn add_path(&mut self) {
        self.0 |= 1;
    }

    pub(crate) const fn add_word(&mut self) {
        self.0 += 2;
    }
}

#[derive(Default)]
pub(crate) struct Chunker {
    word: Vec<u8>,
    path: Vec<u32>,
    body: Vec<u32>,
    stripes: Vec<usize>,
}

impl Chunker {
    pub(crate) fn read(&mut self, path: &str, text: &[u8], mut id: impl FnMut(&[u8]) -> u32) {
        self.path.clear();
        self.body.clear();
        self.stripes.clear();
        words(path.as_bytes(), &mut self.word, |word| {
            self.path.push(id(word));
        });

        let mut start = 0;
        let mut lines = 0;
        for newline in memchr::memchr_iter(b'\n', text) {
            lines += 1;
            if lines == STRIPE_LINES {
                words(&text[start..newline], &mut self.word, |word| {
                    self.body.push(id(word));
                });
                self.stripes.push(self.body.len());
                start = newline + 1;
                lines = 0;
            }
        }
        if start < text.len() || self.stripes.is_empty() {
            words(&text[start..], &mut self.word, |word| {
                self.body.push(id(word));
            });
            self.stripes.push(self.body.len());
        }
    }

    pub(crate) fn chunks(&self) -> impl Iterator<Item = Chunk<'_>> {
        let stripes = self.stripes.len();
        let steps = stripes.saturating_sub(CHUNK_STRIPES).div_ceil(STEP_STRIPES);
        (0..=steps).map(move |step| {
            let first = step * STEP_STRIPES;
            let last = (first + CHUNK_STRIPES).min(stripes);
            let from = if first == 0 {
                0
            } else {
                self.stripes[first - 1]
            };
            Chunk {
                path: if step == 0 { &self.path } else { &[] },
                body: &self.body[from..self.stripes[last - 1]],
            }
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<Box<[u8]>>,
}

impl Query {
    #[must_use]
    pub fn new(text: &str) -> Self {
        let stems = Stems::new();
        let mut terms: Vec<Box<[u8]>> = Vec::new();
        let mut skipped: Vec<Box<[u8]>> = Vec::new();
        words(text.as_bytes(), &mut Vec::new(), |word| {
            let is_stop = std::str::from_utf8(word).is_ok_and(|word| STOP_WORDS.contains(&word));
            let list = if is_stop { &mut skipped } else { &mut terms };
            let stem = stems.stem(word);
            if !list.iter().any(|term| **term == *stem) {
                list.push(stem.into());
            }
        });
        Self {
            terms: if terms.is_empty() { skipped } else { terms },
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub(crate) fn terms(&self) -> &[Box<[u8]>] {
        &self.terms
    }
}

pub(crate) fn digest(parts: &[&str]) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    for part in parts {
        hasher.write(&(part.len() as u64).to_le_bytes());
        hasher.write(part.as_bytes());
    }
    hasher.finish()
}
