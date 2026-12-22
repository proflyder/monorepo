use std::path::PathBuf;

use super::repo::{EVERYTHING, Repo, git_in, search, search_files};
use crate::{Error, Lines, Query, WorkingCopy, linked_copies};

#[test]
fn file_score_adds_a_share_of_further_chunks() {
    let text = format!("{}marker one\n", "filler\n".repeat(250)).repeat(4);
    let mut repo = Repo::with(&[("long.rs", &text), ("b.rs", "marker"), ("c.md", "marker")]);
    let source = repo.source();
    let segment = repo.index(&source);
    let ranked = search_files(&source, Some(&segment), "marker");
    let long = ranked.groups[0]
        .iter()
        .find(|file| file.path == "long.rs")
        .unwrap();
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    let chunks: Vec<_> = hits.iter().filter(|hit| hit.path == "long.rs").collect();
    let expected: f32 = chunks
        .iter()
        .zip([1.0, 0.3, 0.15])
        .map(|(hit, share)| hit.score * share)
        .sum();
    assert_eq!(long.score, expected);
    let lines: Vec<u32> = chunks.iter().take(3).map(|hit| hit.line).collect();
    assert_eq!(long.chunk_lines, lines);
    assert_eq!(ranked.groups[1].len(), 1);
    assert_eq!(ranked.groups[1][0].path, "c.md");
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
