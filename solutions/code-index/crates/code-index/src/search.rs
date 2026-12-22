use code_index_core::{
    Delta, FileHit, Lines, Postings, Query, Ranked, Result, Segment, Source, top_files,
};
use ignore::overrides::{Override, OverrideBuilder};
use serde::Serialize;

use crate::failure::{self, Failure};
use crate::indexer::{Work, with_children};
use crate::render::clean_line;

pub const MAX_TESTS: usize = 2;
pub const MAX_DOCUMENTS: usize = 3;
const PLACES: usize = 2;
const ATTEMPTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Code,
    Test,
    Document,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub path: String,
    pub kind: Kind,
    pub score: f32,
    pub matches: Vec<Match>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Match {
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Results {
    pub found: Vec<Found>,
    pub git_failure: Option<String>,
}

pub struct Request {
    pub query: Query,
    pub paths: Option<Override>,
    pub limit: usize,
}

pub fn path_filter(glob: &str) -> failure::Result<Override> {
    let glob = glob.trim_start_matches("./");
    let wrong = |reason: &str| Failure::usage(format!("invalid --path {glob:?}: {reason}"));
    if glob.is_empty() {
        return Err(wrong("the glob is empty"));
    }
    let mut builder = OverrideBuilder::new("");
    for glob in with_children(&[glob.to_owned()]) {
        builder
            .add(&glob)
            .map_err(|error| wrong(&error.to_string()))?;
    }
    builder.build().map_err(|error| wrong(&error.to_string()))
}

pub fn search(
    source: &Source,
    segment: Option<&Segment>,
    request: &Request,
) -> Result<(Results, Work)> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let (found, git_failure, work) = search_once(source, segment, request)?;
        if attempt == ATTEMPTS || found.iter().all(Option::is_some) {
            let found = found.into_iter().flatten().collect();
            return Ok((Results { found, git_failure }, work));
        }
    }
}

fn search_once(
    source: &Source,
    segment: Option<&Segment>,
    request: &Request,
) -> Result<(Vec<Option<Found>>, Option<String>, Work)> {
    let (delta, git_failure, work) = prepare(source, segment, &request.query)?;
    let postings = Postings::read(segment, &delta, &request.query)?;
    let cap = |most: usize| {
        if request.paths.is_some() {
            request.limit
        } else {
            request.limit.min(most)
        }
    };
    let limits = [request.limit, cap(MAX_TESTS), cap(MAX_DOCUMENTS)];
    let Ranked { groups } = top_files(segment, &delta, &postings, &limits, |path| {
        let is_wanted = request
            .paths
            .as_ref()
            .is_none_or(|paths| !paths.matched(path, false).is_ignore());
        is_wanted.then(|| kind_of(path) as usize)
    });
    let mut lines = Lines::new(&request.query, postings.rarity());
    let mut text = Vec::new();
    let mut found = Vec::new();
    for (kind, files) in [Kind::Code, Kind::Test, Kind::Document]
        .into_iter()
        .zip(groups)
    {
        for file in files {
            found.push(read_lines(source, file, kind, &mut lines, &mut text)?);
        }
    }
    Ok((found, git_failure, work))
}

pub fn prepare(
    source: &Source,
    segment: Option<&Segment>,
    query: &Query,
) -> Result<(Delta, Option<String>, Work)> {
    let mut changes = source.changes(segment)?;
    let git_failure = changes.git_failure.take();
    let has_slow_check = git_failure.is_none() && (changes.walked || changes.asked_git);
    let delta = Delta::build(source, segment, changes, query)?;
    let work = Work {
        files: segment.map_or(0, Segment::file_count) as usize,
        changed: delta.changed_files(),
        rechecked: delta.rechecked_files(),
        has_new_options: segment.is_some_and(|segment| segment.rules_hash() != source.rules_hash()),
        has_slow_check,
    };
    Ok((delta, git_failure, work))
}

fn read_lines(
    source: &Source,
    file: FileHit,
    kind: Kind,
    lines: &mut Lines,
    text: &mut Vec<u8>,
) -> Result<Option<Found>> {
    if !source.text(&file.path, file.hash, text)? {
        return Ok(None);
    }
    let matches = lines
        .best(text, &file.chunk_lines, PLACES)
        .into_iter()
        .map(|place| Match {
            line: place.line,
            text: clean_line(&text[place.text]),
        })
        .collect();
    Ok(Some(Found {
        path: file.path,
        kind,
        score: file.score,
        matches,
    }))
}

pub fn kind_of(path: &str) -> Kind {
    const DOCUMENTS: [&str; 6] = ["md", "markdown", "mdx", "txt", "rst", "adoc"];
    const TESTS: [&str; 7] = [
        "test", "tests", "golden", "fixtures", "testdata", "e2e", "spec",
    ];
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    if DOCUMENTS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
    {
        return Kind::Document;
    }
    let is_test = path
        .split(['/', '_', '.', '-'])
        .any(|part| TESTS.contains(&part) || part.ends_with("Test") || part.ends_with("Tests"));
    if is_test { Kind::Test } else { Kind::Code }
}
