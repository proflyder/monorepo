use std::cmp::Ordering;
use std::ops::Range;

use crate::delta::Delta;
use crate::error::Result;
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
    lists: Vec<Vec<(u32, Code)>>,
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
    chunks: Vec<f32>,
    files: Vec<f32>,
    rarity: Vec<f32>,
}

impl Scores {
    fn count(segment: Option<&Segment>, delta: &Delta, mut postings: Postings) -> Self {
        let base = segment.map_or(0, Segment::chunk_count);
        let base_files = segment.map_or(0, Segment::file_count);
        let live = base - delta.dead_chunks + delta.chunks.len() as u32;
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

        let width = postings.lists.len();
        let mut scores = Self {
            chunks: vec![0.0; base as usize + delta.chunks.len()],
            files: vec![0.0; base_files as usize + delta.files.len()],
            rarity: Vec::with_capacity(width),
        };
        for (slot, list) in postings.lists.iter_mut().enumerate() {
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
            let rarity = rarity(live, list.len() as u32);
            scores.rarity.push(rarity);
            let mut previous = None;
            for &(chunk, code) in list.iter() {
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

struct Files<'a> {
    segment: Option<&'a Segment>,
    delta: &'a Delta,
    base: u32,
    base_chunks: usize,
}

impl<'a> Files<'a> {
    fn path(&self, file: u32) -> &'a str {
        match (file.checked_sub(self.base), self.segment) {
            (Some(live), _) => &self.delta.files[live as usize].path,
            (None, Some(segment)) => segment.file_path(file),
            (None, None) => "",
        }
    }

    fn hash(&self, file: u32) -> u64 {
        match (file.checked_sub(self.base), self.segment) {
            (Some(live), _) => self.delta.files[live as usize].hash,
            (None, Some(segment)) => segment.file_hash(file),
            (None, None) => 0,
        }
    }

    fn chunks(&self, file: u32) -> Range<usize> {
        match (file.checked_sub(self.base), self.segment) {
            (Some(live), _) => {
                let chunks = &self.delta.files[live as usize].chunks;
                self.base_chunks + chunks.start..self.base_chunks + chunks.end
            }
            (None, Some(segment)) => {
                let chunks = segment.chunks_of(file);
                chunks.start as usize..chunks.end as usize
            }
            (None, None) => 0..0,
        }
    }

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
    postings: Postings,
    limits: &[usize],
    group_of: impl Fn(&str) -> Option<usize>,
) -> Ranked {
    let scores = Scores::count(segment, delta, postings);
    let files = Files {
        segment,
        delta,
        base: segment.map_or(0, Segment::file_count),
        base_chunks: segment.map_or(0, Segment::chunk_count) as usize,
    };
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
    Ranked {
        groups,
        rarity: scores.rarity,
    }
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
