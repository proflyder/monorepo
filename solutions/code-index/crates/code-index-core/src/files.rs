use std::ops::Range;

use crate::delta::Delta;
use crate::segment::Segment;

#[derive(Clone, Copy)]
pub struct Files<'a> {
    segment: Option<&'a Segment>,
    delta: &'a Delta,
    pub(crate) base: u32,
    base_chunks: usize,
}

impl<'a> Files<'a> {
    pub(crate) fn new(segment: Option<&'a Segment>, delta: &'a Delta) -> Self {
        Self {
            segment,
            delta,
            base: segment.map_or(0, Segment::file_count),
            base_chunks: segment.map_or(0, Segment::chunk_count) as usize,
        }
    }

    pub(crate) fn all(self) -> impl Iterator<Item = u32> {
        (0..self.base + self.delta.files.len() as u32).filter(move |file| {
            let chunks = self.chunks(*file);
            !chunks.is_empty() && !self.delta.is_dead(chunks.start as u32)
        })
    }

    pub(crate) fn all_live(self) -> impl Iterator<Item = u32> {
        (self.base..self.base + self.delta.files.len() as u32)
            .filter(move |file| !self.chunks(*file).is_empty())
    }

    pub(crate) fn is_dead(self, chunk: u32) -> bool {
        self.delta.is_dead(chunk)
    }

    pub(crate) fn find(self, path: &str) -> Option<u32> {
        let known = self
            .segment
            .and_then(|segment| segment.find_file(path).ok());
        let live = || self.delta.files.iter().position(|file| file.path == path);
        known
            .into_iter()
            .chain(live().map(|live| self.base + live as u32))
            .find(|file| {
                let chunks = self.chunks(*file);
                !chunks.is_empty() && !self.delta.is_dead(chunks.start as u32)
            })
    }

    pub(crate) fn of_chunk(self, chunk: u32) -> u32 {
        let (mut low, mut high) = (0, self.base);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.chunks(middle).end <= chunk as usize {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub(crate) fn path(&self, file: u32) -> &'a str {
        match (file.checked_sub(self.base), self.segment) {
            (Some(live), _) => &self.delta.files[live as usize].path,
            (None, Some(segment)) => segment.file_path(file),
            (None, None) => "",
        }
    }

    pub(crate) fn hash(&self, file: u32) -> u64 {
        match (file.checked_sub(self.base), self.segment) {
            (Some(live), _) => self.delta.files[live as usize].hash,
            (None, Some(segment)) => segment.file_hash(file),
            (None, None) => 0,
        }
    }

    pub(crate) fn chunks(&self, file: u32) -> Range<usize> {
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
}
