use std::cmp::Ordering;

use rayon::prelude::*;

use super::codec::{Reader, put_name, put_posting, put_varint};
use crate::error::{Error, Result};
use crate::source::{Clock, Content, Fingerprint, Source};
use crate::text::{Chunker, Interner, PATH_WEIGHT, Stems};

const MIN_PART_FILES: usize = 64;
const PARTS_PER_THREAD: usize = 8;
pub(super) const MAX_CHUNKS: u64 = 1 << 30;

pub(super) struct FileRow {
    pub(super) path: u32,
    pub(super) fingerprint: Fingerprint,
    pub(super) hash: u64,
    pub(super) chunks: u32,
}

#[derive(Default)]
struct List {
    first: u32,
    first_count: u32,
    last: u32,
    documents: u32,
    rest: Vec<u8>,
}

impl List {
    fn push(&mut self, document: u32, count: u32) {
        if self.documents == 0 {
            self.first = document;
            self.first_count = count;
        } else {
            put_posting(&mut self.rest, document - self.last, count);
        }
        self.last = document;
        self.documents += 1;
    }
}

#[derive(Default)]
pub(super) struct Part {
    pub(super) run: Vec<u8>,
    pub(super) lengths: Vec<u32>,
    pub(super) files: Vec<FileRow>,
}

#[derive(Default)]
struct Counter {
    counts: Vec<u32>,
    touched: Vec<u32>,
}

impl Counter {
    #[inline]
    fn add(&mut self, term: u32, weight: u32) {
        let count = &mut self.counts[term as usize];
        if *count == 0 {
            self.touched.push(term);
        }
        *count += weight;
    }
}

struct Scratch {
    stems: Stems,
    text: Vec<u8>,
    chunker: Chunker,
    words: Interner,
    term_of: Vec<u32>,
    terms: Interner,
    lists: Vec<List>,
    counter: Counter,
}

impl Scratch {
    fn new() -> Self {
        Self {
            stems: Stems::new(),
            text: Vec::with_capacity(1 << 16),
            chunker: Chunker::default(),
            words: Interner::default(),
            term_of: Vec::new(),
            terms: Interner::default(),
            lists: Vec::new(),
            counter: Counter::default(),
        }
    }

    fn add_file(&mut self, path: &str, lengths: &mut Vec<u32>) {
        let Self {
            stems,
            text,
            chunker,
            words,
            term_of,
            terms,
            lists,
            counter,
        } = self;
        chunker.read(path, text, |word| {
            let (id, is_new) = words.intern(word);
            if is_new {
                term_of.push(terms.intern(&stems.stem(word)).0);
            }
            term_of[id as usize]
        });
        if lists.len() < terms.len() {
            lists.resize_with(terms.len(), List::default);
            counter.counts.resize(terms.len(), 0);
        }
        for chunk in chunker.chunks() {
            for &term in chunk.path {
                counter.add(term, PATH_WEIGHT);
            }
            for &term in chunk.body {
                counter.add(term, 1);
            }
            let document = lengths.len() as u32;
            for term in counter.touched.drain(..) {
                let count = std::mem::take(&mut counter.counts[term as usize]);
                lists[term as usize].push(document, count);
            }
            lengths.push(chunk.len());
        }
    }

    fn take_run(&mut self) -> Vec<u8> {
        let mut order: Vec<u32> = (0..self.terms.len() as u32).collect();
        order.sort_unstable_by(|a, b| self.terms.get(*a).cmp(self.terms.get(*b)));
        let mut run = Vec::new();
        let mut previous: &[u8] = &[];
        for term in order {
            let name = self.terms.get(term);
            let list = &mut self.lists[term as usize];
            put_name(&mut run, previous, name);
            for value in [
                list.documents,
                list.first,
                list.first_count,
                list.last,
                list.rest.len() as u32,
            ] {
                put_varint(&mut run, value);
            }
            run.extend_from_slice(&list.rest);
            list.rest.clear();
            list.documents = 0;
            previous = name;
        }
        self.words.clear();
        self.term_of.clear();
        self.terms.clear();
        run.shrink_to_fit();
        run
    }
}

pub(super) fn read(source: &Source, clock: Clock, files: &[String]) -> Result<Vec<Part>> {
    let part = files
        .len()
        .div_ceil(rayon::current_num_threads() * PARTS_PER_THREAD)
        .max(MIN_PART_FILES);
    files
        .par_chunks(part)
        .enumerate()
        .map_init(Scratch::new, |scratch, (index, files)| {
            read_part(source, clock, index * part, files, scratch)
        })
        .collect()
}

fn read_part(
    source: &Source,
    clock: Clock,
    first_file: usize,
    files: &[String],
    scratch: &mut Scratch,
) -> Result<Part> {
    let mut part = Part::default();
    for (offset, path) in files.iter().enumerate() {
        let Some(loaded) = source.load(path, &mut scratch.text)? else {
            continue;
        };
        let first_chunk = part.lengths.len();
        if loaded.content == Content::Text {
            scratch.add_file(path, &mut part.lengths);
        }
        if part.lengths.len() as u64 > MAX_CHUNKS {
            return Err(Error::TooLarge("chunks"));
        }
        part.files.push(FileRow {
            path: (first_file + offset) as u32,
            fingerprint: clock.settle(loaded.fingerprint),
            hash: loaded.hash,
            chunks: (part.lengths.len() - first_chunk) as u32,
        });
    }
    part.run = scratch.take_run();
    Ok(part)
}

pub(super) struct Cursor<'a> {
    pub(super) part: u32,
    pub(super) term: Vec<u8>,
    pub(super) documents: u32,
    pub(super) first: u32,
    pub(super) first_count: u32,
    pub(super) last: u32,
    pub(super) rest: &'a [u8],
    input: Reader<'a>,
}

impl<'a> Cursor<'a> {
    pub(super) fn start(part: u32, run: &'a [u8]) -> Result<Option<Self>> {
        let mut cursor = Self {
            part,
            term: Vec::new(),
            documents: 0,
            first: 0,
            first_count: 0,
            last: 0,
            rest: &[],
            input: Reader::new(run),
        };
        Ok(cursor.advance()?.then_some(cursor))
    }

    pub(super) fn advance(&mut self) -> Result<bool> {
        if self.input.is_empty() {
            return Ok(false);
        }
        self.input.name(&mut self.term)?;
        self.documents = self.input.varint()?;
        self.first = self.input.varint()?;
        self.first_count = self.input.varint()?;
        self.last = self.input.varint()?;
        let length = self.input.varint()? as usize;
        self.rest = self.input.take(length)?;
        Ok(true)
    }
}

impl PartialEq for Cursor<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Cursor<'_> {}

impl PartialOrd for Cursor<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cursor<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        (&other.term, other.part).cmp(&(&self.term, self.part))
    }
}
