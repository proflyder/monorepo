use std::fs::File;
use std::time::Duration;

use super::repo::{EVERYTHING, Repo, git_in, paths, search, search_changes};
use crate::{Options, Query, Segment, Source, build};

fn start() -> (Repo, Source, Segment) {
    let mut repo = Repo::with(&[
        ("a.rs", "alpha marker"),
        ("dir/b.rs", "beta marker"),
        ("dir/sub/c.rs", "gamma marker"),
        ("dir/sub/deep/d.rs", "delta marker"),
        (".gitignore", "*.log\n"),
    ]);
    std::fs::create_dir(repo.path("empty")).unwrap();
    repo.commit();
    let source = repo.source();
    let segment = repo.index(&source);
    (repo, source, segment)
}

fn assert_fast(source: &Source, segment: &Segment, expected: &[&str]) {
    let changes = source.changes(Some(segment)).unwrap();
    assert!(!changes.walked, "full walk was not needed");
    let hits = search_changes(source, Some(segment), changes, "marker", EVERYTHING);
    assert_eq!(paths(&hits), expected);
}

#[test]
fn unchanged_tree_has_no_changes() {
    let (_repo, source, segment) = start();
    let changes = source.changes(Some(&segment)).unwrap();
    assert!(!changes.walked);
    assert!(changes.candidates.is_empty());
    assert_eq!(changes.removed(), 0);
}

#[test]
fn finds_new_nested_and_deleted_files() {
    let (repo, source, segment) = start();
    repo.write("dir/new.rs", "marker");
    repo.write("dir/sub/x/y/z.rs", "marker");
    repo.write("empty/first.rs", "marker");
    repo.write("dir/noise.log", "marker");
    repo.remove("a.rs");
    let expected = [
        "dir/b.rs",
        "dir/new.rs",
        "dir/sub/c.rs",
        "dir/sub/deep/d.rs",
        "dir/sub/x/y/z.rs",
        "empty/first.rs",
    ];
    assert_fast(&source, &segment, &expected);
}

#[test]
fn finds_renamed_files_and_directories() {
    let (repo, source, segment) = start();
    repo.rename("a.rs", "dir/moved.rs");
    repo.rename("dir/sub", "other/sub");
    let expected = [
        "dir/b.rs",
        "dir/moved.rs",
        "other/sub/c.rs",
        "other/sub/deep/d.rs",
    ];
    assert_fast(&source, &segment, &expected);
}

#[test]
fn finds_renames_that_change_only_the_case() {
    let (repo, source, segment) = start();
    repo.rename("a.rs", "A.rs");
    repo.rename("dir/sub", "dir/Sub");
    let expected = ["A.rs", "dir/Sub/c.rs", "dir/Sub/deep/d.rs", "dir/b.rs"];
    assert_fast(&source, &segment, &expected);
}

#[test]
fn finds_a_directory_replaced_by_a_file_and_back() {
    let (repo, source, segment) = start();
    std::fs::remove_dir_all(repo.path("dir/sub")).unwrap();
    repo.write("dir/sub", "marker");
    repo.remove("a.rs");
    repo.write("a.rs/inner.rs", "marker");
    assert_fast(&source, &segment, &["a.rs/inner.rs", "dir/b.rs", "dir/sub"]);
}

#[test]
fn sees_a_same_size_edit_with_restored_mtime() {
    let (repo, source, segment) = start();
    let path = repo.path("a.rs");
    let modified = path.metadata().unwrap().modified().unwrap();
    repo.write("a.rs", "omega marker");
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(modified).unwrap();
    assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
    assert_eq!(
        paths(&search(&source, Some(&segment), "omega", EVERYTHING)),
        ["a.rs"]
    );
    assert!(search(&source, Some(&segment), "alpha", EVERYTHING).is_empty());
}

#[test]
fn touched_file_with_the_same_text_is_not_a_change() {
    let (repo, source, segment) = start();
    repo.write("a.rs", "alpha marker");
    let changes = source.changes(Some(&segment)).unwrap();
    assert_eq!(changes.candidates.len(), 1);
    let delta =
        crate::Delta::build(&source, Some(&segment), changes, &Query::new("alpha")).unwrap();
    assert_eq!((delta.changed_files(), delta.rechecked_files()), (0, 1));
}

#[test]
fn follows_ignore_rule_changes() {
    let (repo, source, segment) = start();
    repo.write("dir/noise.log", "marker");
    repo.write(".gitignore", "deep\n");
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(
        paths(&hits),
        [
            "a.rs",
            "dir/b.rs",
            "dir/noise.log",
            "dir/sub/c.rs",
            "dir/sub/deep/d.rs"
        ]
    );
    repo.git(&["rm", "-q", "--cached", "dir/sub/deep/d.rs"]);
    let hits = search(&source, Some(&segment), "marker", EVERYTHING);
    assert_eq!(
        paths(&hits),
        ["a.rs", "dir/b.rs", "dir/noise.log", "dir/sub/c.rs"]
    );
    repo.write("dir/.gitignore", "*\n");
    repo.git(&["rm", "-q", "--cached", "-r", "dir"]);
    assert_eq!(
        paths(&search(&source, Some(&segment), "marker", EVERYTHING)),
        ["a.rs"]
    );
}

#[test]
fn follows_a_local_exclude_file() {
    let (repo, source, segment) = start();
    repo.write("local.txt", "marker");
    assert!(paths(&search(&source, Some(&segment), "marker", EVERYTHING)).contains(&"local.txt"));
    repo.write(".git/info/exclude", "local.txt\n");
    assert!(!paths(&search(&source, Some(&segment), "marker", EVERYTHING)).contains(&"local.txt"));
}

#[test]
fn follows_the_git_index_for_ignored_files() {
    let (repo, source, segment) = start();
    repo.write("forced.log", "marker");
    assert!(!paths(&search(&source, Some(&segment), "marker", EVERYTHING)).contains(&"forced.log"));
    repo.git(&["add", "-f", "forced.log"]);
    let expected = [
        "a.rs",
        "dir/b.rs",
        "dir/sub/c.rs",
        "dir/sub/deep/d.rs",
        "forced.log",
    ];
    assert_fast(&source, &segment, &expected);
}

#[test]
fn follows_a_branch_switch() {
    let (repo, source, segment) = start();
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("dir/sub/c.rs", "changed marker");
    repo.write("branch/only.rs", "marker");
    repo.remove("a.rs");
    repo.commit();
    assert_fast(
        &source,
        &segment,
        &[
            "branch/only.rs",
            "dir/b.rs",
            "dir/sub/c.rs",
            "dir/sub/deep/d.rs",
        ],
    );
    repo.git(&["checkout", "-q", "-"]);
    assert_fast(
        &source,
        &segment,
        &["a.rs", "dir/b.rs", "dir/sub/c.rs", "dir/sub/deep/d.rs"],
    );
}

#[test]
fn follows_nested_repositories_as_they_come_and_go() {
    let (mut repo, source, segment) = start();
    git_in(&repo.path("dir/sub"), &["init", "-q"]);
    repo.git(&["rm", "-q", "--cached", "-r", "dir/sub"]);
    assert_eq!(
        paths(&search(&source, Some(&segment), "marker", EVERYTHING)),
        ["a.rs", "dir/b.rs"]
    );
    let nested = repo.index(&source);
    std::fs::remove_dir_all(repo.path("dir/sub/.git")).unwrap();
    assert_fast(
        &source,
        &nested,
        &["a.rs", "dir/b.rs", "dir/sub/c.rs", "dir/sub/deep/d.rs"],
    );
}

#[test]
fn rechecks_files_written_just_before_the_build() {
    let mut repo = Repo::with(&[("a.rs", "alpha marker")]);
    let source = Source::open(&repo.root(), &Options::default()).unwrap();
    let path = repo.segment_path();
    build(&source, &path).unwrap();
    let segment = Segment::open(&path).unwrap();
    let changes = source.changes(Some(&segment)).unwrap();
    assert_eq!(changes.candidates.len(), 1);
    std::thread::sleep(Duration::from_millis(2100));
    let settled = repo.index(&source);
    assert!(
        source
            .changes(Some(&settled))
            .unwrap()
            .candidates
            .is_empty()
    );
}

#[test]
fn other_include_rules_force_a_full_comparison() {
    let (repo, _, segment) = start();
    let options = Options {
        include: vec!["dir/**".into()],
        exclude: Vec::new(),
    };
    let source = Source::open(&repo.root(), &options).unwrap();
    let changes = source.changes(Some(&segment)).unwrap();
    assert!(changes.walked);
    let hits = search_changes(&source, Some(&segment), changes, "marker", EVERYTHING);
    assert_eq!(
        paths(&hits),
        ["dir/b.rs", "dir/sub/c.rs", "dir/sub/deep/d.rs"]
    );
}
