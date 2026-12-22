use std::sync::Arc;

use rayon::prelude::*;

use super::Source;
use super::fingerprint::{Clock, Fingerprint};
use super::rules::{Level, Rules};
use crate::error::Result;

const MAX_WALKERS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    RootSecrets,
    SecretName,
    Rule,
    NotUnicode,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Excluded {
    pub path: String,
    pub reason: Reason,
}

#[derive(Debug)]
pub struct Listing {
    pub files: Vec<String>,
    pub excluded: Vec<Excluded>,
    pub(crate) dirs: Vec<(String, Fingerprint)>,
    pub(crate) rules: Rules,
    pub(crate) clock: Clock,
}

#[derive(Debug, Clone)]
pub(super) struct Dir {
    pub(super) path: String,
    pub(super) level: Arc<Level>,
}

#[derive(Default)]
pub(super) struct Walked {
    pub(super) files: Vec<String>,
    pub(super) dirs: Vec<(String, Fingerprint)>,
    pub(super) excluded: Vec<Excluded>,
    pub(super) rule_files: Vec<(String, Fingerprint)>,
}

pub(super) struct Visit {
    fingerprint: Fingerprint,
    pub(super) rule_file: Option<(String, Fingerprint)>,
    pub(super) is_nested: bool,
    pub(super) files: Vec<String>,
    pub(super) dirs: Vec<Dir>,
    excluded: Vec<Excluded>,
}

impl Visit {
    const fn empty(fingerprint: Fingerprint, is_nested: bool) -> Self {
        Self {
            fingerprint,
            rule_file: None,
            is_nested,
            files: Vec::new(),
            dirs: Vec::new(),
            excluded: Vec::new(),
        }
    }
}

pub(super) fn list(source: &Source, mut rules: Rules, clock: Clock) -> Result<Listing> {
    let root = Dir {
        path: String::new(),
        level: rules.base_level(source),
    };
    let threads = rayon::current_num_threads().min(MAX_WALKERS);
    let mut walked = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(|| descend(source, &rules, clock, vec![root])),
        Err(_) => descend(source, &rules, clock, vec![root]),
    };
    walked.files.extend(
        rules
            .tracked_ignored
            .iter()
            .filter(|path| is_tracked_file(source, path))
            .cloned(),
    );
    walked.files.par_sort_unstable();
    walked.files.dedup();
    walked.dirs.par_sort_unstable_by(|a, b| a.0.cmp(&b.0));
    walked.excluded.sort_unstable();
    rules.files.append(&mut walked.rule_files);
    Ok(Listing {
        files: walked.files,
        excluded: walked.excluded,
        dirs: walked.dirs,
        rules,
        clock,
    })
}

pub(super) fn is_tracked_file(source: &Source, path: &str) -> bool {
    source.has_real_parents(path) && Fingerprint::of_file(&source.root.join(path)).is_some()
}

pub(super) fn descend(source: &Source, rules: &Rules, clock: Clock, start: Vec<Dir>) -> Walked {
    let mut walked = Walked::default();
    let mut frontier = start;
    while !frontier.is_empty() {
        let visits: Vec<Option<Visit>> = frontier
            .par_iter()
            .map(|dir| visit(source, rules, clock, dir))
            .collect();
        let mut next = Vec::new();
        for (dir, visit) in frontier.into_iter().zip(visits) {
            let Some(visit) = visit else { continue };
            walked.dirs.push((dir.path, visit.fingerprint));
            walked.files.extend(visit.files);
            walked.excluded.extend(visit.excluded);
            walked.rule_files.extend(visit.rule_file);
            next.extend(visit.dirs);
        }
        frontier = next;
    }
    walked
}

pub(super) fn visit(source: &Source, rules: &Rules, clock: Clock, dir: &Dir) -> Option<Visit> {
    let full = source.root.join(&dir.path);
    let fingerprint = clock.settle(Fingerprint::of_dir(&full)?);
    let mut entries = Vec::new();
    let mut has_rules = false;
    let mut excluded = Vec::new();
    let Ok(listed) = std::fs::read_dir(&full) else {
        return Some(Visit::empty(fingerprint.untrusted(), false));
    };
    for entry in listed.flatten() {
        let name = entry.file_name();
        if name == ".git" {
            if dir.path.is_empty() {
                continue;
            }
            return Some(Visit::empty(fingerprint, true));
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() && !kind.is_file() {
            continue;
        }
        let Some(name) = name.to_str() else {
            excluded.push(Excluded {
                path: join(&dir.path, &name.to_string_lossy()),
                reason: Reason::NotUnicode,
            });
            continue;
        };
        has_rules |= name == ".gitignore" && kind.is_file();
        entries.push((join(&dir.path, name), kind.is_dir()));
    }
    let rule_file = has_rules.then(|| {
        let known = Fingerprint::of_target(&full.join(".gitignore"));
        (join(&dir.path, ".gitignore"), clock.settle(known))
    });
    let level = if has_rules {
        enter(rules, &full, dir)
    } else {
        Arc::clone(&dir.level)
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for (path, is_dir) in entries {
        if level.ignores(&path, is_dir) {
            continue;
        }
        let reason = if is_dir {
            dir_reason(source, &path)
        } else {
            reason(source, &path)
        };
        if let Some(reason) = reason {
            excluded.push(Excluded { path, reason });
        } else if is_dir {
            dirs.push(Dir {
                path,
                level: Arc::clone(&level),
            });
        } else {
            files.push(path);
        }
    }
    Some(Visit {
        fingerprint,
        rule_file,
        is_nested: false,
        files,
        dirs,
        excluded,
    })
}

fn enter(rules: &Rules, full: &std::path::Path, dir: &Dir) -> Arc<Level> {
    Arc::new(Level {
        parent: Some(Arc::clone(&dir.level)),
        prefix: if dir.path.is_empty() {
            0
        } else {
            dir.path.len() + 1
        },
        rules: rules.parse(&full.join(".gitignore")),
    })
}

pub(super) fn level_of(
    source: &Source,
    rules: &Rules,
    base: &Arc<Level>,
    path: &str,
) -> Arc<Level> {
    let mut level = Arc::clone(base);
    let ends = memchr::memchr_iter(b'/', path.as_bytes()).map(|end| &path[..end]);
    let ancestors = (!path.is_empty()).then_some("").into_iter().chain(ends);
    for ancestor in ancestors {
        let full = source.root.join(ancestor);
        if Fingerprint::of_file(&full.join(".gitignore")).is_some() {
            let dir = Dir {
                path: ancestor.to_owned(),
                level,
            };
            level = enter(rules, &full, &dir);
        }
    }
    level
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_owned();
    }
    let mut path = String::with_capacity(dir.len() + name.len() + 1);
    path.push_str(dir);
    path.push('/');
    path.push_str(name);
    path
}

fn dir_reason(source: &Source, path: &str) -> Option<Reason> {
    if path.eq_ignore_ascii_case("secrets") {
        return Some(Reason::RootSecrets);
    }
    source
        .globs
        .matched(path, true)
        .is_ignore()
        .then_some(Reason::Rule)
}

pub(super) fn reason(source: &Source, path: &str) -> Option<Reason> {
    let (top, name) = (
        path.split_once('/').map(|(top, _)| top),
        path.rsplit_once('/').map_or(path, |(_, name)| name),
    );
    if top.is_some_and(|top| top.eq_ignore_ascii_case("secrets")) {
        Some(Reason::RootSecrets)
    } else if is_secret_name(name) {
        Some(Reason::SecretName)
    } else if source.globs.matched(path, false).is_ignore() {
        Some(Reason::Rule)
    } else {
        None
    }
}

fn is_secret_name(name: &str) -> bool {
    const SUFFIXES: [&str; 6] = [".pem", ".key", ".p12", ".jks", ".token", ".env"];
    const PREFIXES: [&str; 1] = [".env"];
    const KEYS: [&str; 5] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "id_xmss"];
    const NAMES: [&str; 2] = [".npmrc", ".netrc"];
    let name = name.as_bytes();
    let starts = |prefix: &str| {
        name.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    let ends = |suffix: &str| {
        name.len()
            .checked_sub(suffix.len())
            .is_some_and(|start| name[start..].eq_ignore_ascii_case(suffix.as_bytes()))
    };
    let is_key = |prefix: &str| {
        starts(prefix)
            && name
                .get(prefix.len())
                .is_none_or(|next| !next.is_ascii_alphabetic())
    };
    SUFFIXES.into_iter().any(ends)
        || PREFIXES.into_iter().any(starts)
        || NAMES
            .into_iter()
            .any(|known| name.eq_ignore_ascii_case(known.as_bytes()))
        || (KEYS.into_iter().any(is_key) || starts("kubeconfig")) && !has_code_extension(name)
}

fn has_code_extension(name: &[u8]) -> bool {
    const CODE: [&str; 34] = [
        "bash", "bazel", "bzl", "c", "cc", "cpp", "cs", "cxx", "dart", "go", "gradle", "groovy",
        "h", "hpp", "java", "js", "jsx", "kt", "kts", "lua", "m", "mjs", "nix", "php", "pl",
        "proto", "ps1", "py", "rb", "rs", "scala", "sh", "swift", "ts",
    ];
    let extension = memchr::memrchr(b'.', name).map_or(&name[..0], |dot| &name[dot + 1..]);
    CODE.into_iter()
        .chain(["tsx", "zsh"])
        .any(|known| extension.eq_ignore_ascii_case(known.as_bytes()))
}
