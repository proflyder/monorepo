use std::cmp::Ordering;

use crate::delta::Delta;
use crate::error::Result;
use crate::files::Files;
use crate::segment::Segment;
use crate::text::{CHUNK_STEP, Code, Query};

const SATURATION: f32 = 1.2;
const LENGTH_SHARE: f32 = 0.75;
const BEST_CHUNKS: usize = 3;
const CHUNK_SHARES: [f32; BEST_CHUNKS] = [1.0, 0.3, 0.15];
const PRESENCE_SHARE: f32 = 0.5;
const PATH_SHARE: f32 = 1.0;

#[derive(Debug, Default)]
pub struct Postings {
    query: Query,
    lists: Vec<Vec<(u32, Code)>>,
    rarity: Vec<f32>,
}

impl Postings {
    pub fn read(segment: Option<&Segment>, delta: &Delta, query: &Query) -> Result<Self> {
        let width = query.terms().len();
        let base = segment.map_or(0, Segment::chunk_count);
        let live = live_chunks(segment, delta);
        let mut lists = vec![Vec::new(); width];
        for (slot, (term, list)) in query.terms().iter().zip(&mut lists).enumerate() {
            if let Some(segment) = segment {
                segment.postings(term, list)?;
            }
            if !delta.dead.is_empty() {
                list.retain(|(chunk, _)| !delta.is_dead(*chunk));
            }
            let codes = delta.codes.iter().skip(slot).step_by(width);
            list.extend(
                (base..)
                    .zip(codes)
                    .filter(|(_, code)| !code.is_empty())
                    .map(|(chunk, code)| (chunk, *code)),
            );
        }
        Ok(Self {
            query: query.clone(),
            rarity: lists
                .iter()
                .map(|list| rarity(live, list.len() as u32))
                .collect(),
            lists,
        })
    }

    #[must_use]
    pub fn only(&self, query: &Query) -> Self {
        let mut part = Self {
            query: query.clone(),
            ..Self::default()
        };
        for term in query.terms() {
            let slot = self.query.terms().iter().position(|known| known == term);
            part.lists
                .push(slot.map_or_else(Vec::new, |slot| self.lists[slot].clone()));
            part.rarity.push(slot.map_or(0.0, |slot| self.rarity[slot]));
        }
        part
    }

    #[must_use]
    pub fn rarity(&self) -> &[f32] {
        &self.rarity
    }
}

fn live_chunks(segment: Option<&Segment>, delta: &Delta) -> u32 {
    segment.map_or(0, Segment::chunk_count) - delta.dead_chunks + delta.chunks.len() as u32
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
}

#[derive(Default)]
struct Scores {
    chunks: Vec<f32>,
    files: Vec<f32>,
}

impl Scores {
    fn count(segment: Option<&Segment>, delta: &Delta, postings: &Postings) -> Self {
        let base = segment.map_or(0, Segment::chunk_count);
        let base_files = segment.map_or(0, Segment::file_count);
        let live = live_chunks(segment, delta);
        let total =
            segment.map_or(0, Segment::total_length) - delta.dead_length + delta.total_length;
        let average = (total as f64 / f64::from(live.max(1))) as f32;
        let file_of = segment.map(files_of_chunks).unwrap_or_default();
        let place = |chunk: u32| {
            chunk.checked_sub(base).map_or_else(
                || {
                    let length = segment.map_or(0, |segment| segment.chunk_length(chunk));
                    (file_of[chunk as usize], length)
                },
                |index| {
                    let chunk = delta.chunks[index as usize];
                    (base_files + chunk.file, chunk.length)
                },
            )
        };

        let mut scores = Self {
            chunks: vec![0.0; base as usize + delta.chunks.len()],
            files: vec![0.0; base_files as usize + delta.files.len()],
        };
        for (list, &rarity) in postings.lists.iter().zip(&postings.rarity) {
            let mut previous = None;
            for &(chunk, code) in list {
                let (file, length) = place(chunk);
                if previous != Some(file) {
                    scores.files[file as usize] += PRESENCE_SHARE * rarity;
                    previous = Some(file);
                }
                if code.is_in_path() {
                    scores.files[file as usize] += PATH_SHARE * rarity;
                }
                if code.count() > 0 {
                    let share = length as f32 / average;
                    let norm = SATURATION * (1.0 - LENGTH_SHARE + LENGTH_SHARE * share);
                    let count = code.count() as f32;
                    scores.chunks[chunk as usize] +=
                        rarity * count * (SATURATION + 1.0) / (count + norm);
                }
            }
        }
        scores
    }
}

fn files_of_chunks(segment: &Segment) -> Vec<u32> {
    let mut files = Vec::with_capacity(segment.chunk_count() as usize);
    for file in 0..segment.file_count() {
        files.resize(segment.chunks_of(file).end as usize, file);
    }
    files
}

impl Files<'_> {
    fn order(&self, a: &(f32, u32), b: &(f32, u32)) -> Ordering {
        b.0.total_cmp(&a.0).then_with(|| {
            if (a.1 < self.base) == (b.1 < self.base) {
                a.1.cmp(&b.1)
            } else {
                self.path(a.1).cmp(self.path(b.1))
            }
        })
    }

    fn hit(&self, score: f32, file: u32, chunks: &[f32]) -> FileHit {
        let mut chunk_lines: Vec<u32> = best_chunks(&chunks[self.chunks(file)])
            .iter()
            .filter(|(score, _)| *score > 0.0)
            .map(|(_, step)| step * CHUNK_STEP + 1)
            .collect();
        if chunk_lines.is_empty() {
            chunk_lines.push(1);
        }
        FileHit {
            path: self.path(file).to_owned(),
            hash: self.hash(file),
            score,
            chunk_lines,
        }
    }
}

pub fn top_files(
    segment: Option<&Segment>,
    delta: &Delta,
    postings: &Postings,
    limits: &[usize],
    group_of: impl Fn(&str) -> Option<usize>,
) -> Ranked {
    let scores = Scores::count(segment, delta, postings);
    let files = Files::new(segment, delta);
    let mut groups: Vec<Vec<(f32, u32)>> = limits.iter().map(|_| Vec::new()).collect();
    for (file, &presence) in (0..).zip(&scores.files) {
        if presence == 0.0 {
            continue;
        }
        if let Some(group) = group_of(files.path(file)).and_then(|group| groups.get_mut(group)) {
            let text: f32 = best_chunks(&scores.chunks[files.chunks(file)])
                .iter()
                .zip(CHUNK_SHARES)
                .map(|((score, _), share)| score * share)
                .sum();
            group.push((text + presence, file));
        }
    }
    let groups = groups
        .into_iter()
        .zip(limits)
        .map(|(mut found, &limit)| {
            if limit < found.len() {
                found.select_nth_unstable_by(limit, |a, b| files.order(a, b));
                found.truncate(limit);
            }
            found.sort_unstable_by(|a, b| files.order(a, b));
            found
                .into_iter()
                .map(|(score, file)| files.hit(score, file, &scores.chunks))
                .collect()
        })
        .collect();
    Ranked { groups }
}

fn best_chunks(scores: &[f32]) -> [(f32, u32); BEST_CHUNKS] {
    let mut best = [(0.0, 0); BEST_CHUNKS];
    for (step, &score) in (0..).zip(scores) {
        let rank = best.iter().position(|(known, _)| score > *known);
        if let Some(rank) = rank {
            best[rank..].rotate_right(1);
            best[rank] = (score, step);
        }
    }
    best
}

fn rarity(chunks: u32, matching: u32) -> f32 {
    let (chunks, matching) = (f64::from(chunks), f64::from(matching));
    (1.0 + (chunks - matching + 0.5) / (matching + 0.5)).ln() as f32
}
