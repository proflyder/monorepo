use std::cmp::Ordering;

use crate::delta::Delta;
use crate::error::Result;
use crate::segment::Segment;
use crate::text::{CHUNK_STEP, Query};

const SATURATION: f32 = 1.2;
const LENGTH_SHARE: f32 = 0.75;
const BEST_CHUNKS: usize = 3;
const CHUNK_SHARES: [f32; BEST_CHUNKS] = [1.0, 0.3, 0.15];

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub line: u32,
    pub score: f32,
    pub hash: u64,
}

#[derive(Debug, Default)]
pub struct Postings {
    lists: Vec<Vec<(u32, u32)>>,
}

impl Postings {
    pub fn read(segment: Option<&Segment>, query: &Query) -> Result<Self> {
        let mut lists = vec![Vec::new(); query.terms().len()];
        if let Some(segment) = segment {
            for (term, list) in query.terms().iter().zip(&mut lists) {
                segment.postings(term, list)?;
            }
        }
        Ok(Self { lists })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileHit {
    pub path: String,
    pub hash: u64,
    pub score: f32,
    pub chunk_lines: Vec<u32>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Ranked {
    pub groups: Vec<Vec<FileHit>>,
    pub rarity: Vec<f32>,
}

#[derive(Default)]
struct Scores {
    base: u32,
    values: Vec<f32>,
    rarity: Vec<f32>,
}

impl Scores {
    fn count(segment: Option<&Segment>, delta: &Delta, mut postings: Postings) -> Self {
        let base = segment.map_or(0, Segment::chunk_count);
        let chunks = base - delta.dead_chunks + delta.chunks.len() as u32;
        let total =
            segment.map_or(0, Segment::total_length) - delta.dead_length + delta.total_length;
        if chunks == 0 {
            return Self::default();
        }
        let average = (total as f64 / f64::from(chunks)) as f32;
        let length_of = |chunk: u32| {
            chunk.checked_sub(base).map_or_else(
                || segment.map_or(0, |segment| segment.chunk_length(chunk)),
                |live| delta.chunks[live as usize].length,
            )
        };

        let width = postings.lists.len();
        let mut rarities = Vec::with_capacity(width);
        let mut scores = vec![0_f32; base as usize + delta.chunks.len()];
        for (slot, list) in postings.lists.iter_mut().enumerate() {
            if !delta.dead.is_empty() {
                list.retain(|(chunk, _)| !delta.is_dead(*chunk));
            }
            let live = delta.counts.iter().skip(slot).step_by(width);
            list.extend(
                (base..)
                    .zip(live)
                    .filter(|(_, count)| **count > 0)
                    .map(|(chunk, count)| (chunk, *count)),
            );
            let rarity = rarity(chunks, list.len() as u32);
            rarities.push(rarity);
            for &(chunk, count) in list.iter() {
                let share = length_of(chunk) as f32 / average;
                let norm = SATURATION * (1.0 - LENGTH_SHARE + LENGTH_SHARE * share);
                let count = count as f32;
                scores[chunk as usize] += rarity * count * (SATURATION + 1.0) / (count + norm);
            }
        }
        Self {
            base,
            values: scores,
            rarity: rarities,
        }
    }
}

#[must_use]
pub fn top(segment: Option<&Segment>, delta: &Delta, postings: Postings, limit: usize) -> Vec<Hit> {
    let Scores {
        base,
        values: scores,
        ..
    } = Scores::count(segment, delta, postings);
    if limit == 0 {
        return Vec::new();
    }
    let place = |chunk: u32| place(segment, delta, base, chunk);
    let order = |a: &u32, b: &u32| -> Ordering {
        scores[*b as usize]
            .total_cmp(&scores[*a as usize])
            .then_with(|| {
                if (*a < base) == (*b < base) {
                    a.cmp(b)
                } else {
                    let (a, b) = (place(*a), place(*b));
                    (a.0, a.1).cmp(&(b.0, b.1))
                }
            })
    };
    let mut best: Vec<u32> = (0..scores.len() as u32)
        .filter(|chunk| scores[*chunk as usize] > 0.0)
        .collect();
    if limit < best.len() {
        best.select_nth_unstable_by(limit, order);
        best.truncate(limit);
    }
    best.sort_unstable_by(order);
    best.into_iter()
        .map(|chunk| {
            let (path, step, hash) = place(chunk);
            Hit {
                path: path.to_owned(),
                line: step * CHUNK_STEP + 1,
                score: scores[chunk as usize],
                hash,
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
struct FileScore<'a> {
    path: &'a str,
    hash: u64,
    score: f32,
    best: [(f32, u32); BEST_CHUNKS],
}

pub fn top_files(
    segment: Option<&Segment>,
    delta: &Delta,
    postings: Postings,
    limits: &[usize],
    group_of: impl Fn(&str) -> Option<usize>,
) -> Ranked {
    let scores = Scores::count(segment, delta, postings);
    let mut groups: Vec<Vec<FileScore>> = limits.iter().map(|_| Vec::new()).collect();
    let mut add = |path, hash, chunks: &[f32]| {
        let Some(best) = best_chunks(chunks) else {
            return;
        };
        if let Some(group) = group_of(path).and_then(|group| groups.get_mut(group)) {
            let score = best
                .iter()
                .zip(CHUNK_SHARES)
                .map(|((score, _), share)| score * share)
                .sum();
            group.push(FileScore {
                path,
                hash,
                score,
                best,
            });
        }
    };
    let (base, live) = scores
        .values
        .split_at_checked(scores.base as usize)
        .unwrap_or_default();
    if let Some(segment) = segment.filter(|_| !base.is_empty()) {
        for file in 0..segment.file_count() {
            let chunks = segment.chunks_of(file);
            let chunks = &base[chunks.start as usize..chunks.end as usize];
            add(segment.file_path(file), segment.file_hash(file), chunks);
        }
    }
    let mut start = 0;
    for chunks in delta.chunks.chunk_by(|a, b| a.file == b.file) {
        let file = &delta.files[chunks[0].file as usize];
        let end = start + chunks.len();
        add(
            &file.path,
            file.hash,
            live.get(start..end).unwrap_or_default(),
        );
        start = end;
    }

    let order =
        |a: &FileScore, b: &FileScore| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(b.path));
    let groups = groups
        .into_iter()
        .zip(limits)
        .map(|(mut files, &limit)| {
            if limit < files.len() {
                files.select_nth_unstable_by(limit, order);
                files.truncate(limit);
            }
            files.sort_unstable_by(order);
            files.into_iter().map(FileHit::from).collect()
        })
        .collect();
    Ranked {
        groups,
        rarity: scores.rarity,
    }
}

impl From<FileScore<'_>> for FileHit {
    fn from(file: FileScore<'_>) -> Self {
        Self {
            path: file.path.to_owned(),
            hash: file.hash,
            score: file.score,
            chunk_lines: file
                .best
                .iter()
                .filter(|(score, _)| *score > 0.0)
                .map(|(_, step)| step * CHUNK_STEP + 1)
                .collect(),
        }
    }
}

fn best_chunks(scores: &[f32]) -> Option<[(f32, u32); BEST_CHUNKS]> {
    let mut best = [(0.0, 0); BEST_CHUNKS];
    for (step, &score) in (0..).zip(scores) {
        let rank = best.iter().position(|(known, _)| score > *known);
        if let Some(rank) = rank {
            best[rank..].rotate_right(1);
            best[rank] = (score, step);
        }
    }
    (best[0].0 > 0.0).then_some(best)
}

fn rarity(chunks: u32, matching: u32) -> f32 {
    let (chunks, matching) = (f64::from(chunks), f64::from(matching));
    (1.0 + (chunks - matching + 0.5) / (matching + 0.5)).ln() as f32
}

fn place<'a>(
    segment: Option<&'a Segment>,
    delta: &'a Delta,
    base: u32,
    chunk: u32,
) -> (&'a str, u32, u64) {
    match (chunk.checked_sub(base), segment) {
        (Some(live), _) => {
            let live = delta.chunks[live as usize];
            let file = &delta.files[live.file as usize];
            (&file.path, live.step, file.hash)
        }
        (None, Some(segment)) => {
            let file = segment.file_of(chunk);
            let step = chunk - segment.chunks_of(file).start;
            (segment.file_path(file), step, segment.file_hash(file))
        }
        (None, None) => ("", 0, 0),
    }
}
