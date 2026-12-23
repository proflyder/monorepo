use std::collections::BTreeMap;
use std::sync::OnceLock;

use memchr::memmem::Finder;
use memchr::{memchr_iter, memrchr};
use rayon::prelude::*;

use crate::delta::Delta;
use crate::error::Result;
use crate::files::Files;
use crate::page::{self, Page, is_word};
use crate::segment::Segment;
use crate::source::{Content, Source};
use crate::text::{Code, Query, name_term};

const MAX_DISTANCE: usize = 3;

pub struct Symbols<'a> {
    source: &'a Source,
    segment: Option<&'a Segment>,
    files: Files<'a>,
    live: Vec<u32>,
    live_names: OnceLock<BTreeMap<String, Vec<u32>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mentions {
    pub files: Vec<(String, Vec<usize>)>,
    pub is_partial: bool,
}

impl<'a> Symbols<'a> {
    #[must_use]
    pub fn new(source: &'a Source, segment: Option<&'a Segment>, delta: &'a Delta) -> Self {
        let files = Files::new(segment, delta);
        Self {
            source,
            segment,
            files,
            live: files.all_live().collect(),
            live_names: OnceLock::new(),
        }
    }

    #[must_use]
    pub fn has(&self, path: &str) -> bool {
        self.files.find(path).is_some()
    }

    pub fn paths(&self) -> impl Iterator<Item = &'a str> {
        let files = self.files;
        files.all().map(move |file| files.path(file))
    }

    pub fn page(&self, path: &str) -> Result<Option<Page>> {
        if !self.has(path) {
            return Ok(None);
        }
        let mut text = Vec::new();
        let content = self.source.content(path, &mut text)?;
        Ok((content == Some(Content::Text)).then(|| Page::new(path, text)))
    }

    pub fn defining(&self, name: &str) -> Result<Vec<&'a str>> {
        let mut term = Vec::new();
        let mut found: Vec<u32> = Vec::new();
        if !name_term(name.as_bytes(), &mut term) {
            return Ok(Vec::new());
        }
        if let Some(segment) = self.segment {
            let mut list = Vec::new();
            segment.postings(&term, &mut list)?;
            found.extend(self.base_files(&list));
        }
        if let Some(files) = self.live_names()?.get(name) {
            found.extend(files);
        }
        Ok(found
            .into_iter()
            .map(|file| self.files.path(file))
            .collect())
    }

    fn base_files(&self, list: &[(u32, Code)]) -> Vec<u32> {
        let mut found: Vec<u32> = Vec::new();
        for &(chunk, _) in list {
            let is_known = found
                .last()
                .is_some_and(|last| self.files.chunks(*last).contains(&(chunk as usize)));
            if !is_known && !self.files.is_dead(chunk) {
                found.push(self.files.of_chunk(chunk));
            }
        }
        found
    }

    fn live_names(&self) -> Result<&BTreeMap<String, Vec<u32>>> {
        if let Some(names) = self.live_names.get() {
            return Ok(names);
        }
        let found: Vec<Vec<(String, u32)>> = self
            .live
            .par_iter()
            .map_init(Vec::new, |text, &file| {
                let path = self.files.path(file);
                let mut found = Vec::new();
                if self.source.content(path, text)? == Some(Content::Text) {
                    page::names(path, text, |_, name| {
                        found.push((String::from_utf8_lossy(name).into_owned(), file));
                    });
                }
                Ok(found)
            })
            .collect::<Result<_>>()?;
        let mut names: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for (name, file) in found.into_iter().flatten() {
            let files = names.entry(name).or_default();
            if files.last() != Some(&file) {
                files.push(file);
            }
        }
        Ok(self.live_names.get_or_init(|| names))
    }

    pub fn closest_name(&self, name: &str) -> Result<Option<String>> {
        let mut closest = Closest::new(name);
        for known in self.live_names()?.keys() {
            closest.offer(known, known);
        }
        if let Some(segment) = self.segment {
            segment.names(|known| closest.offer(known, known))?;
        }
        let mut ordered = closest.found;
        ordered.sort_unstable();
        for (_, name) in ordered {
            if !self.defining(&name)?.is_empty() {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    #[must_use]
    pub fn closest_path(&self, path: &str) -> Option<&'a str> {
        let name = file_name(path);
        let same_name = self
            .paths()
            .filter(|known| file_name(known) == name)
            .max_by_key(|known| shared_parts(known, path));
        if same_name.is_some() {
            return same_name;
        }
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        let mut closest = Closest::new(stem);
        for known in self.paths() {
            let known_name = file_name(known);
            let (other, kind) = known_name.rsplit_once('.').unwrap_or((known_name, ""));
            if kind == extension {
                closest.offer(other, known);
            }
        }
        let best = closest
            .found
            .iter()
            .min_by_key(|(distance, known)| (*distance, usize::MAX - shared_parts(known, path)))?;
        self.files.find(&best.1).map(|file| self.files.path(file))
    }

    pub fn mentions(
        &self,
        names: &[&str],
        limit: usize,
        is_wanted: impl Fn(usize, &str) -> bool,
        order: impl Fn(usize, &str) -> usize,
    ) -> Result<Vec<Mentions>> {
        let mut found = vec![Mentions::default(); names.len()];
        let mut wanted: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (index, name) in names.iter().enumerate() {
            let mut files = self.candidates(name)?;
            files.retain(|file| is_wanted(index, self.files.path(*file)));
            files.sort_by_key(|file| order(index, self.files.path(*file)));
            found[index].is_partial = files.len() > limit;
            files.truncate(limit);
            for file in files {
                wanted.entry(file).or_default().push(index);
            }
        }
        let finders: Vec<Finder<'_>> = names.iter().map(|name| Finder::new(*name)).collect();
        let wanted: Vec<(u32, Vec<usize>)> = wanted.into_iter().collect();
        let places: Vec<Vec<(usize, u32, Vec<usize>)>> = wanted
            .par_iter()
            .map_init(Vec::new, |text, (file, names)| {
                let mut found = Vec::new();
                let content = self.source.content(self.files.path(*file), text)?;
                if content == Some(Content::Text) {
                    for &index in names {
                        let lines = lines_with(text, &finders[index]);
                        if !lines.is_empty() {
                            found.push((index, *file, lines));
                        }
                    }
                }
                Ok(found)
            })
            .collect::<Result<_>>()?;
        for (index, file, lines) in places.into_iter().flatten() {
            let path = self.files.path(file).to_owned();
            found[index].files.push((path, lines));
        }
        for (index, mentions) in found.iter_mut().enumerate() {
            mentions.files.sort_by_key(|(path, _)| order(index, path));
        }
        Ok(found)
    }

    fn candidates(&self, name: &str) -> Result<Vec<u32>> {
        let query = Query::exact(name);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let mut chunks: Option<Vec<u32>> = None;
        if let Some(segment) = self.segment {
            let mut list = Vec::new();
            for term in query.terms() {
                segment.postings(term, &mut list)?;
                let next = list.iter().filter(|(_, code)| code.count() > 0);
                chunks = Some(match chunks {
                    None => next.map(|(chunk, _)| *chunk).collect(),
                    Some(known) => common(&known, next.map(|(chunk, _)| *chunk)),
                });
            }
        }
        let list: Vec<(u32, Code)> = chunks
            .unwrap_or_default()
            .into_iter()
            .map(|chunk| (chunk, Code::ONCE))
            .collect();
        let mut files = self.base_files(&list);
        files.extend(&self.live);
        Ok(files)
    }
}

fn common(known: &[u32], next: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut known = known.iter().copied().peekable();
    next.filter(|chunk| {
        while known.next_if(|other| other < chunk).is_some() {}
        known.peek() == Some(chunk)
    })
    .collect()
}

fn lines_with(text: &[u8], finder: &Finder<'_>) -> Vec<usize> {
    let mut lines = Vec::new();
    let (mut line, mut counted) = (0, 0);
    for at in finder.find_iter(text) {
        let end = at + finder.needle().len();
        let is_inside = |at: Option<usize>| {
            at.and_then(|at| text.get(at))
                .is_some_and(|byte| is_word(*byte))
        };
        if is_inside(at.checked_sub(1)) || is_inside(Some(end)) {
            continue;
        }
        let start = memrchr(b'\n', &text[..at]).map_or(0, |newline| newline + 1);
        if start > counted {
            line += memchr_iter(b'\n', &text[counted..start]).count();
            counted = start;
        }
        if lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    lines
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn shared_parts(path: &str, other: &str) -> usize {
    path.split('/')
        .filter(|part| other.split('/').any(|known| known == *part))
        .count()
}

#[must_use]
pub fn closest<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut closest = Closest::new(name);
    for known in known {
        closest.offer(known, known);
    }
    closest.found.into_iter().min().map(|(_, name)| name)
}

struct Closest {
    wanted: Vec<char>,
    limit: usize,
    found: Vec<(usize, String)>,
}

impl Closest {
    fn new(wanted: &str) -> Self {
        let wanted: Vec<char> = wanted.to_lowercase().chars().collect();
        Self {
            limit: MAX_DISTANCE.min(wanted.len() / 3),
            wanted,
            found: Vec::new(),
        }
    }

    fn offer(&mut self, name: &str, value: &str) {
        if name.len().abs_diff(self.wanted.len()) > self.limit && name.is_ascii() {
            return;
        }
        let distance = distance(&self.wanted, name);
        if distance <= self.limit {
            self.limit = distance;
            self.found.retain(|(known, _)| *known <= distance);
            self.found.push((distance, value.to_owned()));
        }
    }
}

fn distance(wanted: &[char], name: &str) -> usize {
    let mut row: Vec<usize> = (0..=wanted.len()).collect();
    for (index, char) in name.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = index + 1;
        for (at, known) in wanted.iter().enumerate() {
            let is_same = char.to_ascii_lowercase() == *known;
            let next = (diagonal + usize::from(!is_same)).min(row[at].min(row[at + 1]) + 1);
            diagonal = row[at + 1];
            row[at + 1] = next;
        }
    }
    row[wanted.len()]
}
