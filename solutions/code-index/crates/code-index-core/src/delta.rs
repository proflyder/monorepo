use std::ops::Range;

use rayon::prelude::*;

use crate::error::Result;
use crate::segment::Segment;
use crate::source::{Changes, Content, Source};
use crate::text::{Chunker, Code, Interner, Query, Stems};

const OTHER: u32 = u32::MAX;
const MIN_BATCH: usize = 8;

#[derive(Debug, Default)]
pub struct Delta {
    pub(crate) files: Vec<LiveFile>,
    pub(crate) chunks: Vec<LiveChunk>,
    pub(crate) codes: Vec<Code>,
    pub(crate) total_length: u64,
    pub(crate) dead: Vec<bool>,
    pub(crate) dead_chunks: u32,
    pub(crate) dead_length: u64,
    changed_files: usize,
    rechecked_files: usize,
}

#[derive(Debug)]
pub(crate) struct LiveFile {
    pub(crate) path: String,
    pub(crate) hash: u64,
    pub(crate) chunks: Range<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LiveChunk {
    pub(crate) file: u32,
    pub(crate) length: u32,
}

enum Outcome {
    Same,
    Gone(Option<u32>),
    Live {
        base: Option<u32>,
        file: LiveFile,
        lengths: Vec<u32>,
        codes: Vec<Code>,
    },
}

struct Scratch {
    stems: Stems,
    text: Vec<u8>,
    chunker: Chunker,
    words: Interner,
    slots: Vec<u32>,
}

impl Delta {
    pub fn build(
        source: &Source,
        segment: Option<&Segment>,
        changes: Changes,
        query: &Query,
    ) -> Result<Self> {
        let terms = query.terms();
        let outcomes: Vec<Outcome> = changes
            .candidates
            .into_par_iter()
            .with_min_len(MIN_BATCH)
            .map_init(
                || Scratch {
                    stems: Stems::new(),
                    text: Vec::with_capacity(1 << 16),
                    chunker: Chunker::default(),
                    words: Interner::default(),
                    slots: Vec::new(),
                },
                |scratch, candidate| {
                    let known = candidate.base.zip(segment);
                    let hash = known.map(|(file, segment)| segment.file_hash(file));
                    scan(source, candidate.path, candidate.base, hash, terms, scratch)
                },
            )
            .collect::<Result<_>>()?;

        let mut delta = Self::default();
        if let Some(segment) = segment {
            for &file in &changes.removed {
                delta.bury(segment, file);
            }
        }
        delta.changed_files = changes.removed.len();
        for outcome in outcomes {
            let (base, live) = match outcome {
                Outcome::Same => {
                    delta.rechecked_files += 1;
                    continue;
                }
                Outcome::Gone(base) => (base, None),
                Outcome::Live {
                    base,
                    file,
                    lengths,
                    codes,
                } => (base, Some((file, lengths, codes))),
            };
            delta.changed_files += 1;
            if let Some((file, segment)) = base.zip(segment) {
                delta.bury(segment, file);
            }
            if let Some((mut file, lengths, codes)) = live {
                let index = delta.files.len() as u32;
                let start = delta.chunks.len();
                file.chunks = start..start + lengths.len();
                delta.files.push(file);
                delta.codes.extend(codes);
                for length in lengths {
                    delta.total_length += u64::from(length);
                    delta.chunks.push(LiveChunk {
                        file: index,
                        length,
                    });
                }
            }
        }
        Ok(delta)
    }

    #[must_use]
    pub const fn changed_files(&self) -> usize {
        self.changed_files
    }

    #[must_use]
    pub const fn rechecked_files(&self) -> usize {
        self.rechecked_files
    }

    fn bury(&mut self, segment: &Segment, file: u32) {
        self.dead.resize(segment.chunk_count() as usize, false);
        for chunk in segment.chunks_of(file) {
            self.dead[chunk as usize] = true;
            self.dead_chunks += 1;
            self.dead_length += u64::from(segment.chunk_length(chunk));
        }
    }

    pub(crate) fn is_dead(&self, chunk: u32) -> bool {
        self.dead.get(chunk as usize).is_some_and(|dead| *dead)
    }
}

fn scan(
    source: &Source,
    path: String,
    base: Option<u32>,
    known_hash: Option<u64>,
    terms: &[Box<[u8]>],
    scratch: &mut Scratch,
) -> Result<Outcome> {
    let Scratch {
        stems,
        text,
        chunker,
        words,
        slots,
    } = scratch;
    let Some(loaded) = source.load(&path, text)? else {
        return Ok(Outcome::Gone(base));
    };
    if known_hash == Some(loaded.hash) {
        return Ok(Outcome::Same);
    }
    let mut lengths = Vec::new();
    let mut codes = Vec::new();
    if loaded.content == Content::Text {
        chunker.read(&path, text, |word| {
            let (id, is_new) = words.intern(word);
            if is_new {
                let stem = stems.stem(word);
                let slot = terms.iter().position(|term| **term == *stem);
                slots.push(slot.map_or(OTHER, |slot| slot as u32));
            }
            slots[id as usize]
        });
        for chunk in chunker.chunks() {
            let first = codes.len();
            codes.resize(first + terms.len(), Code::default());
            for &slot in chunk.path.iter().filter(|slot| **slot != OTHER) {
                codes[first + slot as usize].add_path();
            }
            for &slot in chunk.body.iter().filter(|slot| **slot != OTHER) {
                codes[first + slot as usize].add_word();
            }
            lengths.push(chunk.len());
        }
    }
    let file = LiveFile {
        path,
        hash: loaded.hash,
        chunks: 0..0,
    };
    Ok(Outcome::Live {
        base,
        file,
        lengths,
        codes,
    })
}
