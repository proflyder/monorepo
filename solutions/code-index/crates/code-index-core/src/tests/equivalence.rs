use std::fs::File;

use rayon::prelude::*;

use super::repo::{EVERYTHING, Repo, search, search_files};
use crate::{Hit, Options, Segment, Source, build};

const NAMES: [&str; 5] = ["a.rs", "b.rs", "Readme.md", "queueWorker.kt", "note.log"];
const DIRS: [&str; 6] = ["", "src", "src/deep", "src/deep/er", "docs", "zeta"];
const WORDS: [&str; 10] = [
    "lease",
    "leases",
    "queue",
    "scheduler",
    "expired",
    "HTTPServer",
    "retry_count",
    "worker",
    "alpha",
    "beta",
];
const QUERIES: [&str; 4] = [
    "expired lease queue",
    "worker rs md",
    "http server retry alpha",
    "beta",
];

pub(super) fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed >> 8
}

fn pick<'a>(seed: &mut u64, items: &[&'a str]) -> &'a str {
    items[(next(seed) % items.len() as u64) as usize]
}

fn random_path(seed: &mut u64) -> String {
    let (dir, name) = (pick(seed, &DIRS), pick(seed, &NAMES));
    if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    }
}

fn random_text(seed: &mut u64) -> String {
    let lines = [0, 3, 30, 130, 260][(next(seed) % 5) as usize];
    (0..lines)
        .map(|_| format!("{} {}\n", pick(seed, &WORDS), pick(seed, &WORDS)))
        .collect()
}

fn clear_way(repo: &Repo, path: &str) {
    let mut current = repo.root();
    for part in path.split('/') {
        current.push(part);
        if current.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
            std::fs::remove_file(&current).unwrap();
        }
    }
}

fn step(repo: &Repo, seed: &mut u64) {
    let path = random_path(seed);
    let full = repo.path(&path);
    match next(seed) % 12 {
        0..=3 => {
            clear_way(repo, &path);
            repo.write(&path, random_text(seed));
        }
        4 if full.is_file() => std::fs::remove_file(&full).unwrap(),
        5 if full.is_file() => {
            let target = random_path(seed);
            if target != path {
                clear_way(repo, &target);
                repo.rename(&path, &target);
            }
        }
        6 => {
            let (from, to) = (pick(seed, &DIRS[1..]), pick(seed, &DIRS[1..]));
            let free = !to.starts_with(from) && !from.starts_with(to) && !repo.path(to).exists();
            if free && repo.path(from).is_dir() {
                repo.rename(from, to);
            }
        }
        7 => drop(std::fs::remove_dir_all(repo.path(pick(seed, &DIRS[2..])))),
        8 if full.is_file() => {
            let modified = full.metadata().unwrap().modified().unwrap();
            let text = std::fs::read_to_string(&full)
                .unwrap()
                .replace("alpha", "gamma");
            std::fs::write(&full, text).unwrap();
            File::options()
                .write(true)
                .open(&full)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
        9 => {
            let rules = pick(
                seed,
                &["*.log\n", "docs\n!docs/a.rs\n", "deep/\n*.md\n", ""],
            );
            repo.write(pick(seed, &[".gitignore", "src/.gitignore"]), rules);
        }
        10 => drop(repo.git(&["add", "-A"])),
        11 if full.is_file() => drop(repo.git(&["add", "-f", &path])),
        _ => {}
    }
}

fn results(source: &Source, segment: Option<&Segment>) -> Vec<Vec<Hit>> {
    let mut all = Vec::new();
    for query in QUERIES {
        for limit in [3, EVERYTHING] {
            all.push(search(source, segment, query, limit));
        }
    }
    all
}

#[test]
fn base_with_delta_equals_a_full_rebuild() {
    (1..=16_u64).into_par_iter().for_each(|case| {
        let mut seed = case * 0x9E37_79B9;
        let mut repo = Repo::new();
        for _ in 0..12 {
            step(&repo, &mut seed);
        }
        let source = if case % 4 == 0 {
            Source::open(&repo.root(), &Options::default()).unwrap()
        } else {
            repo.source()
        };
        let mut base = repo.index(&source);
        for round in 0..6 {
            for _ in 0..=next(&mut seed) % 4 {
                step(&repo, &mut seed);
            }
            let live = results(&source, Some(&base));
            assert_eq!(source.list().unwrap().files, repo.git_files());
            let rebuilt = repo.index(&source);
            assert_eq!(
                live,
                results(&source, Some(&rebuilt)),
                "case {case} round {round}"
            );
            assert_eq!(
                live,
                results(&source, None),
                "case {case} round {round} in memory"
            );
            for query in QUERIES {
                let live = search_files(&source, Some(&base), query);
                assert_eq!(live, search_files(&source, Some(&rebuilt), query));
                assert_eq!(live, search_files(&source, None, query));
            }
            for pair in live.chunks(2) {
                assert_eq!(pair[0], pair[1][..pair[1].len().min(3)]);
            }
            if next(&mut seed).is_multiple_of(3) {
                base = rebuilt;
            }
        }
    });
}

#[test]
fn build_does_not_depend_on_the_number_of_threads() {
    let mut repo = Repo::new();
    let mut seed = 5;
    for index in 0..400 {
        repo.write(
            &format!("d{}/f{index}.rs", index % 9),
            random_text(&mut seed),
        );
    }
    let source = repo.source();
    let mut built = Vec::new();
    for threads in [1, 3, 8] {
        let path = repo.segment_path();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| build(&source, &path)).unwrap();
        built.push(std::fs::read(path).unwrap());
    }
    assert!(built[0] == built[1] && built[1] == built[2]);
}

#[test]
fn equal_scores_are_ordered_by_path_and_line() {
    let text = "same words here\n".repeat(320);
    let mut repo = Repo::with(&[("b/x.rs", &text), ("d/x.rs", &text)]);
    let source = repo.source();
    let base = repo.index(&source);
    repo.write("a/x.rs", &text);
    repo.write("c/x.rs", &text);
    let hits = search(&source, Some(&base), "same", EVERYTHING);
    let places: Vec<(&str, u32)> = hits
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line))
        .collect();
    let full: Vec<(&str, u32)> = places
        .iter()
        .copied()
        .filter(|(_, line)| *line < 201)
        .collect();
    let expected: Vec<(&str, u32)> = ["a/x.rs", "b/x.rs", "c/x.rs", "d/x.rs"]
        .into_iter()
        .flat_map(|path| [(path, 1), (path, 101)])
        .collect();
    assert_eq!(full, expected);
    for limit in 1..hits.len() {
        assert_eq!(search(&source, Some(&base), "same", limit), hits[..limit]);
    }
}
