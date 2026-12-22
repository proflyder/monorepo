use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use code_index_core::{
    Block, Counter, Delta, Page, Postings, Query, Result, Segment, Source, Symbols, top_files,
};
use ignore::overrides::Override;
use rayon::prelude::*;

use crate::answer::{Answer, BlockText, FilePart, OutlineItem, can_halve, numbered};
use crate::indexer::Work;
use crate::pages::Pages;
use crate::related::{self, Shown, is_noise};
use crate::render::clean;
use crate::search::{kind_of, prepare};

const FILES_PER_QUERY: usize = 14;
const MAX_TESTS: usize = 2;
const MAX_DOCUMENTS: usize = 3;
const MAX_FILES: usize = 5;
const MAX_BLOCK: usize = 110;
const PART_OF_BLOCK: usize = 56;
const LINES_BEFORE: usize = 25;
const MIN_SHARE: f32 = 0.33;
const FILE_BASE: f32 = 0.35;
const NAME_BONUS: f32 = 0.8;
const SATURATION: f32 = 1.2;
const USUAL_LINES: f32 = 25.0;
const OTHER_FILES: usize = 8;
const LISTED: usize = 3;
const GENERATED_HEAD: usize = 5;

pub struct Request {
    queries: Vec<Query>,
    words: Query,
    paths: Option<Override>,
}

struct Candidate {
    path: String,
    page: Arc<Page>,
    block: Block,
    score: f32,
}

impl Request {
    pub fn new(texts: &[String], paths: Option<Override>) -> Self {
        let mut queries: Vec<Query> = texts
            .iter()
            .filter(|text| text.split_whitespace().nth(1).is_some())
            .map(|text| Query::new(text))
            .filter(|query| !query.is_empty())
            .collect();
        let words = Query::new(&texts.join(" "));
        if queries.is_empty() {
            queries.push(words.clone());
        }
        let words = Query::all(&[queries.clone(), vec![words]].concat());
        Self {
            queries,
            words,
            paths,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

pub fn context(
    source: &Source,
    segment: Option<&Segment>,
    request: &Request,
    budget: usize,
) -> Result<((Answer, Option<String>), Work)> {
    let (delta, git_failure, work) = prepare(source, segment, &request.words)?;
    let postings = Postings::read(segment, &delta, &request.words)?;
    let mut groups = rank(segment, &delta, &postings, request);
    let symbols = Symbols::new(source, segment, &delta);
    let mut pages = Pages::new(&symbols);
    let mut answer = Answer::default();
    let main = groups.iter().position(|group| !group.is_empty());
    if let Some(main) = main {
        let files = std::mem::take(&mut groups[main]);
        let blocks = budget * 68 / 100;
        let shown = fill(&mut pages, &files, request, &postings, blocks, &mut answer)?;
        let has = |path: &str| shown.iter().any(|part| part.path == path);
        let rest = files.iter().filter(|(path, _)| !has(path));
        answer.other_files = list(rest, OTHER_FILES);
        answer.tests = list(groups[1].iter(), LISTED);
        answer.documents = list(groups[2].iter(), LISTED);
        let room = budget.saturating_sub(answer.print().len());
        related::add(&mut pages, &shown, room, &mut answer)?;
    }
    Ok(((answer, git_failure), work))
}

fn list<'a>(files: impl Iterator<Item = &'a (String, f32)>, most: usize) -> Vec<String> {
    files.take(most).map(|(path, _)| clean(path)).collect()
}

fn rank(
    segment: Option<&Segment>,
    delta: &Delta,
    postings: &Postings,
    request: &Request,
) -> [Vec<(String, f32)>; 3] {
    let limits = if request.paths.is_some() {
        [FILES_PER_QUERY; 3]
    } else {
        [FILES_PER_QUERY, MAX_TESTS, MAX_DOCUMENTS]
    };
    let mut scores: [BTreeMap<String, f32>; 3] = Default::default();
    for query in &request.queries {
        let ranked = top_files(segment, delta, &postings.only(query), &limits, |path| {
            let is_wanted = request
                .paths
                .as_ref()
                .is_none_or(|paths| !paths.matched(path, false).is_ignore());
            (is_wanted && !is_noise(path)).then(|| kind_of(path) as usize)
        });
        let best = ranked
            .groups
            .iter()
            .find_map(|group| group.first())
            .map_or(1.0, |hit| hit.score);
        for (scores, group) in scores.iter_mut().zip(ranked.groups) {
            for hit in group {
                let score = scores.entry(hit.path).or_default();
                *score = score.max(hit.score / best);
            }
        }
    }
    scores.map(|scores| {
        let mut files: Vec<(String, f32)> = scores.into_iter().collect();
        files.sort_by(|a, b| b.1.total_cmp(&a.1));
        files
    })
}

fn fill(
    pages: &mut Pages<'_>,
    files: &[(String, f32)],
    request: &Request,
    postings: &Postings,
    budget: usize,
    answer: &mut Answer,
) -> Result<Vec<Shown>> {
    let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
    pages.load(&paths)?;
    let mut read = Vec::new();
    for (path, score) in files {
        if let Some(page) = pages.get(path)?
            && !is_generated(&page)
        {
            read.push((path, *score, page));
        }
    }
    let mut candidates: Vec<Candidate> = read
        .par_iter()
        .map_init(
            || Counter::new(&request.words),
            |counter, (path, score, page)| {
                let scored = score_blocks(page, *score, counter, postings.rarity());
                scored
                    .into_iter()
                    .map(|(block, score)| Candidate {
                        path: (*path).clone(),
                        page: Arc::clone(page),
                        block,
                        score,
                    })
                    .collect::<Vec<_>>()
            },
        )
        .flatten_iter()
        .collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));

    let best = candidates.first().map_or(0.0, |candidate| candidate.score);
    let mut counter = Counter::new(&request.words);
    let mut parts: BTreeMap<String, (usize, Vec<Candidate>, bool)> = BTreeMap::new();
    let mut size = 0;
    for mut candidate in candidates {
        if candidate.score < best * MIN_SHARE {
            break;
        }
        if candidate.block.lines.len() > MAX_BLOCK {
            candidate.block.lines = best_part(&candidate, &mut counter, postings.rarity());
        }
        let known = parts.get(&candidate.path);
        if known.is_none() && parts.len() == MAX_FILES {
            continue;
        }
        let halves = known.map_or_else(|| can_halve(&candidate.page), |known| known.2);
        let used = known.map_or(0, |known| known.0);
        let bytes = numbered(&candidate.page, candidate.block.lines.clone(), halves).len();
        if size + bytes > budget || used + bytes > budget * 62 / 100 {
            continue;
        }
        size += bytes;
        let part = parts
            .entry(candidate.path.clone())
            .or_insert_with(|| (0, Vec::new(), halves));
        part.0 += bytes;
        part.1.push(candidate);
    }
    let mut shown = Vec::new();
    for (path, (_, mut chosen, halves)) in parts {
        chosen.sort_by_key(|candidate| candidate.block.lines.start);
        answer.files.push(file_part(&path, &chosen, halves));
        shown.extend(chosen.into_iter().map(|candidate| Shown {
            path: path.clone(),
            lines: candidate.block.lines,
            name: Some(candidate.block.name).filter(|name| !name.is_empty()),
            weight: candidate.score,
        }));
    }
    shown.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    Ok(shown)
}

fn is_generated(page: &Page) -> bool {
    let head = page.text(0..page.line_count().min(GENERATED_HEAD));
    let head = String::from_utf8_lossy(head).to_lowercase();
    head.contains("do not edit") || head.contains("@generated")
}

fn score_blocks(
    page: &Page,
    file_score: f32,
    counter: &mut Counter<'_>,
    rarity: &[f32],
) -> Vec<(Block, f32)> {
    let all: f32 = rarity.iter().sum();
    let (mut counts, mut in_name) = (Vec::new(), Vec::new());
    let mut scored = Vec::new();
    for block in page.blocks() {
        counter.count(page.text(block.lines.clone()), &mut counts);
        counter.count(block.name.as_bytes(), &mut in_name);
        let length = block.lines.len() as f32 / USUAL_LINES;
        let norm = SATURATION * 0.6f32.mul_add(length, 0.4);
        let mut score = 0.0;
        for ((&count, &named), &rarity) in counts.iter().zip(&in_name).zip(rarity) {
            if count > 0 {
                let count = count as f32;
                score += rarity * count * (SATURATION + 1.0) / (count + norm);
                score += if named > 0 { rarity * NAME_BONUS } else { 0.0 };
            }
        }
        if score > 0.0 {
            scored.push((block, score / all * (FILE_BASE + file_score)));
        }
    }
    scored
}

fn best_part(candidate: &Candidate, counter: &mut Counter<'_>, rarity: &[f32]) -> Range<usize> {
    let lines = candidate.block.lines.clone();
    let mut counts = Vec::new();
    let mut best = (0.0, lines.start);
    for line in lines.clone() {
        counter.count(candidate.page.line(line), &mut counts);
        let words = counts.iter().zip(rarity).filter(|(count, _)| **count > 0);
        let score: f32 = words.map(|(_, rarity)| rarity).sum();
        if score > best.0 {
            best = (score, line);
        }
    }
    let start = best.1.saturating_sub(LINES_BEFORE).max(lines.start);
    start..(start + PART_OF_BLOCK).min(lines.end)
}

fn file_part(path: &str, chosen: &[Candidate], halves: bool) -> FilePart {
    let page = &chosen[0].page;
    let mut blocks = Vec::new();
    let mut last = 0;
    for candidate in chosen {
        let lines = candidate.block.lines.start.max(last)..candidate.block.lines.end;
        if lines.is_empty() {
            continue;
        }
        last = lines.end;
        blocks.push(BlockText {
            from: lines.start + 1,
            to: lines.end,
            text: numbered(page, lines, halves),
        });
    }
    let is_shown = |line: usize| {
        chosen
            .iter()
            .any(|candidate| candidate.block.lines.contains(&line))
    };
    let mut part = FilePart {
        path: clean(path),
        lines: page.line_count(),
        blocks,
        outline: page
            .blocks()
            .into_iter()
            .filter(|block| !block.name.is_empty() && !is_shown(block.line))
            .map(|block| OutlineItem {
                name: clean(&block.name),
                from: block.line + 1,
                to: block.lines.end,
            })
            .collect(),
    };
    part.trim_outline();
    part
}
