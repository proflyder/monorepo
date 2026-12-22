use std::path::PathBuf;

use super::repo::{EVERYTHING, Repo, git_in, search, search_files};
use crate::{Error, Lines, Query, WorkingCopy, linked_copies};

const CHUNK: usize = 120;
const STEP: usize = 100;

fn count(text: &str, term: &str) -> f64 {
    let is_match = |word: &&str| word.trim_end_matches('s').eq_ignore_ascii_case(term);
    let words = text.split(|char: char| !char.is_alphanumeric());
    words.filter(is_match).count() as f64
}

fn chunks_of(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let more = lines.len().saturating_sub(CHUNK).div_ceil(STEP);
    (0..=more)
        .map(|step| {
            let end = (step * STEP + CHUNK).min(lines.len());
            lines[step * STEP..end].join("\n")
        })
        .collect()
}

fn expected_scores(files: &[(&str, &str)], terms: &[&str]) -> Vec<(String, f64)> {
    let chunks: Vec<Vec<String>> = files.iter().map(|(_, text)| chunks_of(text)).collect();
    let length = |chunk: &String| {
        let words = chunk.split(|char: char| !char.is_alphanumeric());
        words.filter(|word| word.len() > 1).count() as f64
    };
    let total = chunks.iter().flatten().count() as f64;
    let average = chunks.iter().flatten().map(length).sum::<f64>() / total;
    let rarity = |term: &str| {
        let matching = files.iter().zip(&chunks).map(|((path, _), chunks)| {
            let is_match = |(step, chunk): (usize, &String)| {
                count(chunk, term) > 0.0 || step == 0 && count(path, term) > 0.0
            };
            chunks
                .iter()
                .enumerate()
                .filter(|item| is_match(*item))
                .count()
        });
        let matching = matching.sum::<usize>() as f64;
        (1.0 + (total - matching + 0.5) / (matching + 0.5)).ln()
    };
    let mut scores = Vec::new();
    for ((path, text), chunks) in files.iter().zip(&chunks) {
        let mut values: Vec<f64> = chunks
            .iter()
            .map(|chunk| {
                let norm = 1.2 * (0.25 + 0.75 * length(chunk) / average);
                let bm25 = |term: &&str| {
                    let count = count(chunk, term);
                    rarity(term) * count * 2.2 / (count + norm)
                };
                terms.iter().map(bm25).sum()
            })
            .collect();
        values.sort_by(|a, b| b.total_cmp(a));
        let mut score: f64 = values
            .iter()
            .zip([1.0, 0.3, 0.15])
            .map(|(a, b)| a * b)
            .sum();
        for term in terms {
            let is_in_path = count(path, term) > 0.0;
            if is_in_path || count(text, term) > 0.0 {
                score += 0.5 * rarity(term);
            }
            if is_in_path {
                score += rarity(term);
            }
        }
        if score > 0.0 {
            scores.push((path.to_string(), score));
        }
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scores
}

#[test]
fn file_scores_follow_the_formula() {
    let long = format!("{}marker queue\n", "filler text\n".repeat(130)).repeat(5);
    let late = format!("{}marker\n", "filler\n".repeat(400));
    let files = [
        ("alpha.rs", "marker marker queue\nother"),
        ("empty/queue.rs", ""),
        ("late.rs", &late),
        ("long.rs", &long),
        ("marker/marker/queue.rs", "nothing here"),
        ("marker/zeta.rs", "queues\nmarker"),
        ("other.rs", "nothing"),
    ];
    let mut repo = Repo::with(&files);
    let source = repo.source();
    let segment = repo.index(&source);
    for (query, terms) in [
        ("marker", &["marker"][..]),
        ("the queue marker", &["queue", "marker"]),
        ("queue zeta nothing", &["queue", "zeta", "nothing"]),
    ] {
        let expected = expected_scores(&files, terms);
        for base in [Some(&segment), None] {
            let found = search(&source, base, query, EVERYTHING);
            assert_eq!(found.len(), expected.len(), "{query}");
            for (found, (path, score)) in found.iter().zip(&expected) {
                assert_eq!(&found.path, path, "{query}");
                assert!(
                    (f64::from(found.score) - score).abs() < 1e-4,
                    "{query} {path}"
                );
            }
        }
    }
}

#[test]
fn a_file_that_matches_only_by_its_path_is_found() {
    let mut repo = Repo::with(&[("lease/a.rs", "one"), ("b.rs", "two"), ("c.md", "lease")]);
    let source = repo.source();
    let segment = repo.index(&source);
    repo.write("lease/new.rs", "");
    let ranked = search_files(&source, Some(&segment), "lease");
    let code: Vec<_> = ranked.groups[0]
        .iter()
        .map(|file| (file.path.as_str(), file.chunk_lines.as_slice()))
        .collect();
    assert_eq!(code, [("lease/a.rs", &[1][..]), ("lease/new.rs", &[1])]);
    assert_eq!(ranked.groups[1].len(), 1);
}

fn best(text: &str, query: &str, rarity: &[f32], chunk_lines: &[u32]) -> Vec<(u32, String)> {
    let query = Query::new(query);
    Lines::new(&query, rarity)
        .best(text.as_bytes(), chunk_lines, 2)
        .into_iter()
        .map(|place| (place.line, text[place.text].to_owned()))
        .collect()
}

#[test]
fn lines_with_rare_words_and_definitions_win() {
    let text =
        "use lease;\n\n\n\nlet lease = 1;\n\n\n\nqueue lease\n\n\n\n    pub(crate) fn lease() {\n";
    assert_eq!(
        best(text, "lease queue", &[1.0, 3.0], &[1]),
        [
            (9, "queue lease".to_owned()),
            (13, "    pub(crate) fn lease() {".to_owned())
        ]
    );
}

#[test]
fn lines_are_taken_only_from_the_given_chunks() {
    let mut text = "lease\n".to_owned();
    text.push_str(&"filler\n".repeat(300));
    text.push_str("leases \u{43e}\u{447}\u{435}\u{440}\u{435}\u{434}\u{44c}\n");
    let found = best(&text, "lease", &[1.0], &[201]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, 302);
}

#[test]
fn a_match_only_in_the_path_shows_a_definition() {
    let found = best(
        "\nuse x;\nstruct Alpha;\nfn beta() {}\n",
        "lease",
        &[1.0],
        &[1],
    );
    assert_eq!(found, [(3, "struct Alpha;".to_owned())]);
    assert!(best("\n\n", "lease", &[1.0], &[1]).is_empty());
    assert!(best("", "lease", &[1.0], &[1]).is_empty());
}

#[test]
fn a_linked_worktree_belongs_to_the_common_directory() {
    let repo = Repo::with(&[("dir/a.rs", "marker")]);
    repo.commit();
    let linked = repo.outside().join("linked");
    let gone = repo.outside().join("gone");
    for path in [&linked, &gone] {
        repo.git(&["worktree", "add", "-q", "--detach", path.to_str().unwrap()]);
    }
    std::fs::remove_dir_all(&gone).unwrap();
    let outside = repo.outside().canonicalize().unwrap();

    let main = WorkingCopy::containing(&repo.path("dir")).unwrap();
    assert_eq!(main.root, outside.join("copy"));
    assert!(main.is_main);
    let copy = WorkingCopy::containing(&linked.join("dir")).unwrap();
    assert_eq!(copy.root, outside.join("linked"));
    assert!(!copy.is_main);
    assert_eq!(copy.common_dir, main.common_dir);
    let expected: Vec<PathBuf> = ["gone", "linked"].map(|name| outside.join(name)).into();
    assert_eq!(linked_copies(&main.common_dir).unwrap(), expected);

    std::fs::create_dir(repo.path("nested")).unwrap();
    git_in(&repo.path("nested"), &["init", "-q"]);
    let nested = WorkingCopy::containing(&repo.path("nested")).unwrap();
    assert_ne!(nested.common_dir, main.common_dir);
    assert!(matches!(
        WorkingCopy::containing(repo.outside()),
        Err(Error::NotGit(_))
    ));
}
