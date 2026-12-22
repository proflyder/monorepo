use super::repo::{Repo, git_in};
use crate::{Error, Options, Source};

fn assert_matches_git(repo: &Repo) {
    assert_eq!(repo.source().list().unwrap().files, repo.git_files());
}

#[test]
fn matches_git_with_nested_rules() {
    let repo = Repo::with(&[
        (
            ".gitignore",
            "*.log\n/build/\n!keep.log\nout\n# note\ndocs/*.tmp\n**/cache/**\n",
        ),
        ("a.log", "x"),
        ("keep.log", "x"),
        ("build/x.rs", "x"),
        ("sub/build/x.rs", "x"),
        ("sub/.gitignore", "!a.log\n*.rs\n!x.rs\n/only_here\n"),
        ("sub/a.log", "x"),
        ("sub/y.rs", "x"),
        ("sub/only_here", "x"),
        ("sub/deep/only_here", "x"),
        ("sub/out/file", "x"),
        ("docs/a.tmp", "x"),
        ("docs/b/a.tmp", "x"),
        ("x/cache/y/z", "x"),
        ("self/.gitignore", "*\n"),
        ("self/file", "x"),
        (".ignore", "*.md\n"),
        ("read.md", "x"),
        (".hidden/file", "x"),
        ("name with space", "x"),
    ]);
    assert_matches_git(&repo);
    repo.commit();
    assert_matches_git(&repo);
}

#[test]
fn matches_git_for_tracked_ignored_and_excluded_files() {
    let repo = Repo::with(&[
        ("gen/a.rs", "x"),
        ("gen/b.rs", "x"),
        ("c.rs", "x"),
        ("d.rs", "x"),
    ]);
    repo.commit();
    repo.write(".gitignore", "gen/\nc.rs\n");
    repo.write("gen/new.rs", "x");
    repo.write(".git/info/exclude", "local.txt\n");
    repo.write("local.txt", "x");
    assert_matches_git(&repo);
    repo.remove("gen/a.rs");
    assert_matches_git(&repo);
}

#[test]
fn follows_ignorecase_and_the_configured_excludes_file() {
    let repo = Repo::with(&[
        (".gitignore", "UPPER.rs\n"),
        ("upper.rs", "x"),
        ("mine.txt", "x"),
    ]);
    let excludes = repo.outside().join("excludes");
    std::fs::write(&excludes, "mine.txt\n").unwrap();
    repo.git(&["config", "core.excludesFile", excludes.to_str().unwrap()]);
    for value in ["true", "false"] {
        repo.git(&["config", "core.ignorecase", value]);
        assert_matches_git(&repo);
    }
}

#[test]
fn stops_at_nested_repositories() {
    let repo = Repo::with(&[("a.rs", "x"), ("nested/b.rs", "x")]);
    git_in(&repo.path("nested"), &["init", "-q"]);
    assert_eq!(repo.source().list().unwrap().files, ["a.rs"]);
}

#[test]
fn lists_a_linked_worktree() {
    let repo = Repo::with(&[("a.rs", "x"), (".gitignore", "*.log\n")]);
    repo.write(".git/info/exclude", "local.txt\n");
    repo.commit();
    repo.git(&["worktree", "add", "-q", "../linked"]);
    let linked = repo.outside().join("linked");
    std::fs::write(linked.join("local.txt"), "x").unwrap();
    std::fs::write(linked.join("new.rs"), "x").unwrap();
    let source = Source::open(&linked, &Options::default()).unwrap();
    assert_eq!(
        source.list().unwrap().files,
        [".gitignore", "a.rs", "new.rs"]
    );
}

#[test]
fn applies_include_and_exclude_rules() {
    let repo = Repo::with(&[("src/a.rs", "x"), ("src/b.md", "x"), ("gen/c.rs", "x")]);
    let options = Options {
        include: vec!["*.rs".into()],
        exclude: vec!["gen/".into()],
    };
    let source = Source::open(&repo.root(), &options).unwrap();
    assert_eq!(source.list().unwrap().files, ["src/a.rs"]);
    assert_ne!(source.rules_hash(), repo.source().rules_hash());
}

#[test]
fn rejects_a_directory_that_is_not_a_repository_root() {
    let repo = Repo::with(&[("sub/a.rs", "x")]);
    let opened = Source::open(&repo.path("sub"), &Options::default());
    assert!(matches!(opened, Err(Error::NotGit(_))));
}
