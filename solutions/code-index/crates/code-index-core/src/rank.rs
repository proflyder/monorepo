use std::cmp::Ordering;

use crate::delta::Delta;
use crate::error::Result;
use crate::segment::Segment;
use crate::text::{CHUNK_STEP, Query};

const SATURATION: f32 = 1.2;
const LENGTH_SHARE: f32 = 0.75;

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

#[must_use]
pub fn top(
    segment: Option<&Segment>,
    delta: &Delta,
    mut postings: Postings,
    limit: usize,
) -> Vec<Hit> {
    let base = segment.map_or(0, Segment::chunk_count);
    let chunks = base - delta.dead_chunks + delta.chunks.len() as u32;
    let total = segment.map_or(0, Segment::total_length) - delta.dead_length + delta.total_length;
    if chunks == 0 || limit == 0 {
        return Vec::new();
    }
    let average = (total as f64 / f64::from(chunks)) as f32;
    let length_of = |chunk: u32| {
        chunk.checked_sub(base).map_or_else(
            || segment.map_or(0, |segment| segment.chunk_length(chunk)),
            |live| delta.chunks[live as usize].length,
        )
    };

    let width = postings.lists.len();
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
        for &(chunk, count) in list.iter() {
            let share = length_of(chunk) as f32 / average;
            let norm = SATURATION * (1.0 - LENGTH_SHARE + LENGTH_SHARE * share);
            let count = count as f32;
            scores[chunk as usize] += rarity * count * (SATURATION + 1.0) / (count + norm);
        }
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
