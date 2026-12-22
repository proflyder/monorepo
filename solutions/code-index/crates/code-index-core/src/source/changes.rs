use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use rayon::prelude::*;

use super::fingerprint::{Clock, Fingerprint};
use super::walk::{Dir, Visit, descend, is_tracked_file, level_of, visit};
use super::{Source, rules};
use crate::error::{Error, Result};
use crate::segment::Segment;

const MIN_BATCH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Candidate {
    pub path: String,
    pub(crate) base: Option<u32>,
}

#[derive(Debug, Default)]
pub struct Changes {
    pub candidates: Vec<Candidate>,
    pub(crate) removed: Vec<u32>,
    pub walked: bool,
    pub asked_git: bool,
    pub git_failure: Option<String>,
}

impl Changes {
    #[must_use]
    pub const fn removed(&self) -> usize {
        self.removed.len()
    }
}

impl Source {
    pub fn changes(&self, segment: Option<&Segment>) -> Result<Changes> {
        let Some(segment) = segment else {
            let candidates = self.list()?.files.into_iter();
            return Ok(Changes {
                candidates: candidates
                    .map(|path| Candidate { path, base: None })
                    .collect(),
                walked: true,
                ..Changes::default()
            });
        };
        if segment.rules_hash() != self.rules_hash() || !segment.rules().are_current(self) {
            return self.compare_listing(segment);
        }
        self.compare_fingerprints(segment)?
            .map_or_else(|| self.compare_listing(segment), Ok)
    }

    fn compare_listing(&self, segment: &Segment) -> Result<Changes> {
        let (listing, git_failure) = self.list_after(segment.rules())?;
        let mut removed = Vec::new();
        let mut known = Vec::with_capacity(segment.file_count() as usize);
        let mut candidates = Vec::new();
        let mut base = 0;
        for path in listing.files {
            while base < segment.file_count() && segment.file_path(base) < path.as_str() {
                removed.push(base);
                base += 1;
            }
            if base < segment.file_count() && segment.file_path(base) == path {
                known.push(base);
                base += 1;
            } else {
                candidates.push(Candidate { path, base: None });
            }
        }
        removed.extend(base..segment.file_count());
        self.compare_files(segment, &known, &mut removed, &mut candidates);
        Ok(Changes {
            git_failure,
            ..finish(removed, candidates, true)
        })
    }

    fn compare_files(
        &self,
        segment: &Segment,
        files: &[u32],
        removed: &mut Vec<u32>,
        candidates: &mut Vec<Candidate>,
    ) {
        let states: Vec<(u32, bool)> = files
            .par_iter()
            .with_min_len(MIN_BATCH)
            .map_init(
                || PathBuf::with_capacity(256),
                |full, &file| {
                    join_into(full, self, segment.file_path(file));
                    match Fingerprint::of_file(full) {
                        Some(now) if now == segment.file_fingerprint(file) => None,
                        Some(_) => Some((file, true)),
                        None => Some((file, false)),
                    }
                },
            )
            .flatten_iter()
            .collect();
        for (file, exists) in states {
            if exists {
                candidates.push(Candidate {
                    path: segment.file_path(file).to_owned(),
                    base: Some(file),
                });
            } else {
                removed.push(file);
            }
        }
    }

    fn compare_fingerprints(&self, segment: &Segment) -> Result<Option<Changes>> {
        let (changed, mut gone_dirs) = self.compare_dirs(segment);
        let mut gone = vec![false; segment.file_count() as usize];
        let Some(visits) = self.visit_known(segment, &changed, &gone_dirs) else {
            return Ok(None);
        };
        for (dir, visit) in &visits {
            for file in direct_children(segment.files_under(dir), dir, |file| {
                segment.file_path(file)
            }) {
                gone[file as usize] |= visit
                    .files
                    .binary_search_by(|path| path.as_str().cmp(segment.file_path(file)))
                    .is_err();
            }
            for child in direct_children(segment.dirs_under(dir), dir, |dir| segment.dir_path(dir))
            {
                let path = segment.dir_path(child);
                if visit
                    .dirs
                    .binary_search_by(|dir| dir.path.as_str().cmp(path))
                    .is_err()
                {
                    gone_dirs.insert(path);
                }
            }
        }
        for dir in &gone_dirs {
            for file in segment.files_under(dir) {
                gone[file as usize] = true;
            }
        }

        let mut found = Vec::new();
        let mut added = Vec::new();
        for (dir, visit) in visits {
            if !is_inside(dir, &gone_dirs) {
                found.extend(visit.files);
                added.extend(
                    visit
                        .dirs
                        .into_iter()
                        .filter(|dir| segment.find_dir(&dir.path).is_err()),
                );
            }
        }
        let clock = Clock::now(Duration::ZERO);
        found.extend(descend(self, segment.rules(), clock, added).files);
        found.retain(|path| segment.find_file(path).is_err());
        let asked_git = !segment.rules().index_is_current(self);
        let mut git_failure = None;
        let tracked = if asked_git {
            match rules::tracked_ignored(self) {
                Err(Error::Git { message, .. }) => {
                    git_failure = Some(message);
                    None
                }
                tracked => Some(tracked?),
            }
        } else {
            None
        };
        found.extend(self.compare_tracked_ignored(segment, tracked.as_deref(), &mut gone));
        let mut candidates = found
            .into_iter()
            .map(|path| Candidate { path, base: None })
            .collect();

        let mut removed = Vec::new();
        let mut known = Vec::with_capacity(gone.len());
        for (file, gone) in (0..).zip(gone) {
            if gone {
                removed.push(file);
            } else {
                known.push(file);
            }
        }
        self.compare_files(segment, &known, &mut removed, &mut candidates);
        Ok(Some(Changes {
            asked_git,
            git_failure,
            ..finish(removed, candidates, false)
        }))
    }

    fn compare_dirs<'a>(&self, segment: &'a Segment) -> (Vec<&'a str>, BTreeSet<&'a str>) {
        let states: Vec<(u32, bool)> = (0..segment.dir_count())
            .into_par_iter()
            .with_min_len(MIN_BATCH)
            .map_init(
                || PathBuf::with_capacity(256),
                |full, dir| {
                    join_into(full, self, segment.dir_path(dir));
                    match Fingerprint::of_dir(full) {
                        Some(now) if now == segment.dir_fingerprint(dir) => None,
                        now => Some((dir, now.is_some())),
                    }
                },
            )
            .flatten_iter()
            .collect();
        let mut changed = Vec::new();
        let mut gone = BTreeSet::new();
        for (dir, exists) in states {
            if exists {
                changed.push(segment.dir_path(dir));
            } else {
                gone.insert(segment.dir_path(dir));
            }
        }
        (changed, gone)
    }

    fn visit_known<'a>(
        &self,
        segment: &Segment,
        dirs: &[&'a str],
        gone: &BTreeSet<&str>,
    ) -> Option<Vec<(&'a str, Visit)>> {
        let rules = segment.rules();
        let clock = Clock::now(Duration::ZERO);
        let base = rules.base_level(self);
        let rule_files: BTreeSet<&str> =
            rules.files.iter().map(|(path, _)| path.as_str()).collect();
        let visits: Option<Vec<Option<(&str, Visit)>>> = dirs
            .par_iter()
            .map(|&path| {
                if is_inside(path, gone) {
                    return Some(None);
                }
                let dir = Dir {
                    path: path.to_owned(),
                    level: level_of(self, rules, &base, path),
                };
                let Some(mut visit) = visit(self, rules, clock, &dir) else {
                    return Some(None);
                };
                let has_new_rules = visit
                    .rule_file
                    .as_ref()
                    .is_some_and(|(path, _)| !rule_files.contains(path.as_str()));
                if has_new_rules || visit.is_nested && !segment.files_under(path).is_empty() {
                    return None;
                }
                visit.files.sort_unstable();
                visit.dirs.sort_unstable_by(|a, b| a.path.cmp(&b.path));
                Some(Some((path, visit)))
            })
            .collect();
        visits.map(|visits| visits.into_iter().flatten().collect())
    }

    fn compare_tracked_ignored(
        &self,
        segment: &Segment,
        current: Option<&[String]>,
        gone: &mut [bool],
    ) -> Vec<String> {
        let known = &segment.rules().tracked_ignored;
        if current.is_some() {
            for path in known {
                if let Ok(file) = segment.find_file(path) {
                    gone[file as usize] = true;
                }
            }
        }
        let mut found = Vec::new();
        for path in current.unwrap_or(known) {
            let exists = is_tracked_file(self, path);
            match segment.find_file(path) {
                Ok(file) => gone[file as usize] = !exists,
                Err(_) if exists => found.push(path.clone()),
                Err(_) => {}
            }
        }
        found
    }
}

fn direct_children<'a>(
    range: Range<u32>,
    dir: &str,
    path: impl Fn(u32) -> &'a str,
) -> impl Iterator<Item = u32> {
    let prefix = if dir.is_empty() { 0 } else { dir.len() + 1 };
    range.filter(move |&child| {
        path(child)
            .get(prefix..)
            .is_some_and(|name| !name.is_empty() && !name.contains('/'))
    })
}

fn is_inside(path: &str, dirs: &BTreeSet<&str>) -> bool {
    !dirs.is_empty()
        && (dirs.contains("")
            || dirs.contains(path)
            || memchr::memchr_iter(b'/', path.as_bytes()).any(|end| dirs.contains(&path[..end])))
}

fn join_into(full: &mut PathBuf, source: &Source, path: &str) {
    full.clear();
    full.push(&source.root);
    full.push(path);
}

fn finish(mut removed: Vec<u32>, mut candidates: Vec<Candidate>, walked: bool) -> Changes {
    removed.sort_unstable();
    candidates.sort_unstable();
    candidates.dedup_by(|a, b| a.path == b.path);
    Changes {
        candidates,
        removed,
        walked,
        git_failure: None,
        asked_git: walked,
    }
}
