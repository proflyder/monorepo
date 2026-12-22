use std::os::unix::fs::symlink;

use serde_json::Value;

use super::setup::{Lab, found};

#[test]
fn code_comes_first_then_two_tests_then_three_documents() {
    let mut files = vec![
        (
            "src/lease.rs".to_owned(),
            "\n\npub fn lease() {}\nlet x = lease();",
        ),
        ("src/other.rs".to_owned(), "lease"),
        ("src/tests/lease.rs".to_owned(), "lease lease lease"),
        ("app/LeaseTest.kt".to_owned(), "lease lease lease"),
        ("app/fixtures/lease.kt".to_owned(), "lease"),
    ];
    for name in 0..5 {
        files.push((format!("docs/lease{name}.md"), "lease lease lease"));
    }
    let lab = Lab::new();
    let files: Vec<_> = files
        .iter()
        .map(|(path, text)| (path.as_str(), *text))
        .collect();
    lab.project("shop", &files);
    let output = lab.ok("shop/src", &["search", "lease"]);
    let paths = found(&output);
    assert_eq!(paths[..2], ["src/lease.rs", "src/other.rs"]);
    assert_eq!(paths.len(), 7);
    assert!(paths[2..4].iter().all(|path| !path.starts_with("docs/")));
    assert!(paths[4..].iter().all(|path| path.starts_with("docs/")));
    assert!(output.starts_with("src/lease.rs:3: pub fn lease() {}\n"));
    assert!(output.contains("\nTests:\n") && output.contains("\nDocuments:\n"));

    let limited = lab.ok("shop", &["search", "lease", "--limit", "1"]);
    assert_eq!(found(&limited).len(), 3);
    assert_eq!(found(&limited)[0], "src/lease.rs");
    for (glob, count) in [("docs/**", 5), ("app", 2), ("**", 10)] {
        let output = lab.ok("shop", &["search", "lease", "--path", glob]);
        assert_eq!(found(&output).len(), count, "{glob}: {output}");
    }
    for glob in ["src/**", "src", "./src/"] {
        let output = lab.ok("shop", &["search", "lease", "--path", glob, "--limit", "3"]);
        assert_eq!(
            found(&output),
            ["src/lease.rs", "src/other.rs", "src/tests/lease.rs"]
        );
    }
}

#[test]
fn json_has_a_stable_shape() {
    let lab = Lab::with(
        "shop",
        &[("a.rs", "x\n  fn marker() {}"), ("b.md", "marker")],
    );
    let output = lab.ok("shop", &["search", "marker", "--json"]);
    let report: Value = serde_json::from_str(&output).unwrap();
    let keys: Vec<&String> = report.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 5);
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["project"], "shop");
    assert_eq!(report["root"], lab.path("shop").to_str().unwrap());
    assert_eq!(report["truncated"], false);
    let first = &report["results"][0];
    assert_eq!(
        (&first["path"], &first["kind"]),
        (&"a.rs".into(), &"code".into())
    );
    assert!(first["score"].as_f64().unwrap() > 0.0);
    assert_eq!(first["matches"][0]["line"], 2);
    assert_eq!(first["matches"][0]["text"], "fn marker() {}");
    assert_eq!(report["results"][1]["kind"], "document");
    let empty = lab.ok("shop", &["search", "absentword", "--json"]);
    let empty: Value = serde_json::from_str(&empty).unwrap();
    assert_eq!(empty["results"], Value::Array(Vec::new()));
}

#[test]
fn nothing_found_is_a_success_with_a_hint() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    let output = lab.ok("shop", &["search", "absentword"]);
    assert!(output.contains("Nothing found") && output.contains("rg"));
    let output = lab.ok("shop", &["search", "marker", "--path", "docs/**"]);
    assert!(output.contains("Nothing found"));
    lab.repo("empty", &[]);
    lab.ok("empty", &["project", "add"]);
    assert!(
        lab.ok("empty", &["search", "marker"])
            .contains("Nothing found")
    );
}

#[test]
fn output_stays_within_its_limits() {
    let long = format!("  marker {}\n", "\u{44f}\u{6f22}\u{1f980} ".repeat(400));
    let text = format!("{long}\n\n\n\n\n{long}");
    let lab = Lab::new();
    let names: Vec<String> = (0..60)
        .map(|name| format!("src/{}/{name}.rs", "deep".repeat(5)))
        .collect();
    let files: Vec<_> = names
        .iter()
        .map(|path| (path.as_str(), text.as_str()))
        .collect();
    lab.project("shop", &files);
    let output = lab.ok("shop", &["search", "marker", "--limit", "60"]);
    assert!(
        output.len() <= 4096 && output.len() > 3500,
        "{}",
        output.len()
    );
    assert!(output.lines().all(|line| line.chars().count() <= 160));
    assert!(output.contains("--path") && output.contains("--limit"));
    let json = lab.ok("shop", &["search", "marker", "--limit", "60", "--json"]);
    assert!(json.len() <= 4096 && json.len() > 3000, "{}", json.len());
    let report: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(report["truncated"], true);
    let short = lab.ok("shop", &["search", "marker", "--limit", "3"]);
    assert!(!short.contains("Output cut"));
}

#[test]
fn a_full_answer_keeps_tests_and_documents() {
    let deep = "deep".repeat(20);
    let text = format!("marker {}", "word ".repeat(40));
    let names: Vec<String> = (0..30)
        .flat_map(|name| {
            [
                format!("src/{deep}/{name}.rs"),
                format!("tests/{deep}/{name}.rs"),
                format!("docs/{deep}/{name}.md"),
            ]
        })
        .collect();
    let files: Vec<_> = names
        .iter()
        .map(|path| (path.as_str(), text.as_str()))
        .collect();
    let lab = Lab::new();
    lab.project("shop", &files);
    for (path, limit) in [(None, "30"), (Some("**"), "30"), (None, "10")] {
        for json in [false, true] {
            let mut arguments = vec!["search", "marker", "--limit", limit, "--json"];
            arguments.truncate(if json { 5 } else { 4 });
            arguments.extend(path.iter().flat_map(|path| ["--path", path]));
            let output = lab.ok("shop", &arguments);
            assert!(output.len() <= 4096);
            let count = |dir: &str| output.matches(&format!("{dir}/{deep}")).count();
            assert!(count("src") >= 5, "{output}");
            assert_eq!((count("tests"), count("docs")), (2, 3), "{output}");
        }
    }
}

#[test]
fn files_cannot_inject_terminal_sequences() {
    let hostile =
        "marker \x1b[31mred\x07 \x1b]0;title\x07 \u{9b}2J \u{202e}back\r\x08\x7f\u{2028}end";
    let lab = Lab::with(
        "shop",
        &[("a.rs", hostile), ("b\x1b[2Jmarker.rs", "marker")],
    );
    lab.write("shop/c.rs", b"marker \xff\xfe\x1b[0m bytes");
    for extra in [None, Some("--json")] {
        let mut arguments = vec!["search", "marker"];
        arguments.extend(extra);
        let output = lab.ok("shop", &arguments);
        let is_safe = |char: char| {
            char == '\n' || !char.is_control() && !matches!(char, '\u{2028}' | '\u{202e}')
        };
        assert!(output.chars().all(is_safe), "{output:?}");
        assert!(!output.contains("\\u00"), "{output}");
        assert!(output.contains("[31mred") && output.contains("bytes"));
    }
}

#[test]
fn each_worktree_has_its_own_answers() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.git("shop", &["worktree", "add", "-q", "--detach", "../linked"]);
    lab.write("linked/only.rs", "marker");
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])), ["a.rs"]);
    let both = ["a.rs", "only.rs"];
    assert_eq!(found(&lab.ok("linked", &["search", "marker"])), both);
    let by_id = ["search", "marker", "--project", "shop"];
    assert_eq!(found(&lab.ok("linked", &by_id)), both);
    assert_eq!(found(&lab.ok("", &by_id)), ["a.rs"]);
    assert_eq!(lab.names("shop").len(), 2);
}

#[test]
fn links_out_of_the_root_are_not_read() {
    let lab = Lab::with("shop", &[("dir/a.rs", "marker"), ("b.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    std::fs::rename(lab.path("shop/dir"), lab.path("outside")).unwrap();
    symlink("../outside", lab.path("shop/dir")).unwrap();
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])), ["b.rs"]);
}

#[test]
fn many_changes_are_answered_at_once_and_rebuilt_in_the_background() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    let first = lab.names("shop");
    assert!(first[0].ends_with("-g1.seg"));
    for name in 0..200 {
        lab.write(&format!("shop/new/{name}.rs"), "filler");
    }
    lab.ok("shop", &["search", "marker"]);
    assert_eq!(lab.names("shop"), first);
    lab.write("shop/new/last.rs", "marker");
    let output = lab.ok("shop", &["search", "marker"]);
    assert_eq!(found(&output).len(), 2);
    lab.wait_for("shop", |names| {
        names.len() == 1 && names[0].ends_with("-g2.seg")
    });
    assert_eq!(lab.ok("shop", &["search", "marker"]), output);
    assert_eq!(lab.names("shop").len(), 1);
}

#[test]
fn slow_checks_lead_to_a_rebuild_once_the_index_has_settled() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    lab.write("shop/b.rs", "marker");
    lab.git("shop", &["add", "-A"]);
    lab.ok("shop", &["search", "marker"]);
    assert!(lab.names("shop")[0].ends_with("-g1.seg"));
    lab.make_segment_old("shop");
    lab.ok("shop", &["search", "marker"]);
    lab.wait_for("shop", |names| {
        names.len() == 1 && names[0].ends_with("-g2.seg")
    });
}
