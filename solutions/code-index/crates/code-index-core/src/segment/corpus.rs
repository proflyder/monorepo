use std::cmp::Ordering;

use rayon::prelude::*;

use super::codec::{Reader, put_name, put_posting, put_varint};
use crate::error::{Error, Result};
use crate::page;
use crate::source::{Clock, Content, Fingerprint, Source};
use crate::text::{CHUNK_STEP, Chunker, Code, Interner, Stems, name_term};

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
    first_code: Code,
    last: u32,
    documents: u32,
    rest: Vec<u8>,
}

impl List {
    fn push(&mut self, document: u32, code: Code) {
        if self.documents == 0 {
            self.first = document;
            self.first_code = code;
        } else {
            put_posting(&mut self.rest, document - self.last, code);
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
    codes: Vec<Code>,
    touched: Vec<u32>,
}

impl Counter {
    #[inline]
    fn code(&mut self, term: u32) -> &mut Code {
        let code = &mut self.codes[term as usize];
        if code.is_empty() {
            self.touched.push(term);
        }
        code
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
    names: Vec<(u32, u32)>,
    name: Vec<u8>,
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
            names: Vec::new(),
            name: Vec::new(),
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
            names,
            name,
        } = self;
        chunker.read(path, text, |word| {
            let (id, is_new) = words.intern(word);
            if is_new {
                term_of.push(terms.intern(&stems.stem(word)).0);
            }
            term_of[id as usize]
        });
        names.clear();
        page::names(path, text, |line, found| {
            if name_term(found, name) {
                names.push((line as u32 / CHUNK_STEP, terms.intern(name).0));
            }
        });
        if lists.len() < terms.len() {
            lists.resize_with(terms.len(), List::default);
            counter.codes.resize(terms.len(), Code::default());
        }
        let last = chunker.chunks().count().saturating_sub(1) as u32;
        let mut names = names.iter().peekable();
        for (step, chunk) in (0..).zip(chunker.chunks()) {
            for &term in chunk.path {
                counter.code(term).add_path();
            }
            for &term in chunk.body {
                counter.code(term).add_word();
            }
            while let Some((_, term)) = names.next_if(|(at, _)| (*at).min(last) <= step) {
                counter.code(*term).add_word();
            }
            let document = lengths.len() as u32;
            for term in counter.touched.drain(..) {
                let code = std::mem::take(&mut counter.codes[term as usize]);
                lists[term as usize].push(document, code);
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
                list.first_code.bits(),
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
    pub(super) first_code: Code,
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
            first_code: Code::default(),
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
        self.first_code = Code::from_bits(self.input.varint()?);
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
