use std::os::unix::fs::{PermissionsExt, symlink};

use super::setup::{Lab, found};

const REGISTRY: &str = "home/registry.json";

#[test]
fn adding_from_a_subdirectory_or_a_worktree_registers_the_project_once() {
    let lab = Lab::new();
    lab.repo("My Shop", &[("src/a.rs", "marker")]);
    lab.git(
        "My Shop",
        &["worktree", "add", "-q", "--detach", "../linked"],
    );
    assert!(lab.ok("linked", &["project", "add"]).contains("as my-shop"));
    let registry = std::fs::read(lab.path(REGISTRY)).unwrap();
    for (place, extra) in [("My Shop/src", None), ("linked", Some("other"))] {
        let mut arguments = vec!["project", "add", "--exclude", "x"];
        arguments.extend(extra.iter().flat_map(|id| ["--id", id]));
        assert!(lab.ok(place, &arguments).contains("nothing changed"));
    }
    assert_eq!(std::fs::read(lab.path(REGISTRY)).unwrap(), registry);

    lab.repo("elsewhere/my-shop", &[]);
    let error = lab.fails("elsewhere/my-shop", &["project", "add"], 2);
    assert!(error.contains("taken") && error.contains("--id"));
    lab.ok("elsewhere/my-shop", &["project", "add", "--id", "second"]);
    let list = lab.ok("", &["project", "list"]);
    assert!(list.contains("my-shop  ") && list.contains("second  "));
    let mode = |path: &str| lab.path(path).metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("home"), mode(REGISTRY)), (0o700, 0o600));
}

#[test]
fn refuses_places_that_cannot_be_projects() {
    let lab = Lab::new();
    std::fs::create_dir(lab.path("plain")).unwrap();
    assert!(lab.fails("plain", &["project", "add"], 2).contains("git"));
    lab.fails("", &["project", "add", "absent"], 2);
    lab.git("", &["init", "-q", "--bare", "bare"]);
    assert!(lab.fails("bare", &["project", "add"], 2).contains("bare"));
    lab.repo("seed", &[("a.rs", "marker")]);
    lab.git("", &["clone", "-q", "--bare", "seed", "hub/.git"]);
    lab.git(
        "hub/.git",
        &["worktree", "add", "-q", "--detach", "../copy"],
    );
    assert!(
        lab.fails("hub/copy", &["project", "add"], 2)
            .contains("bare")
    );
    for id in ["..", "../x", "A", "a_b", "-a", "", &"a".repeat(41)] {
        lab.fails("seed", &["project", "add", &format!("--id={id}")], 2);
        lab.fails("seed", &["project", "remove", "--", id], 2);
    }
    for glob in ["!a", "a{b"] {
        lab.fails("seed", &["project", "add", "--exclude", glob], 2);
    }
    assert!(!lab.path(REGISTRY).exists());
}

#[test]
fn unregistered_places_give_code_3_without_a_command_to_register() {
    let lab = Lab::with("known", &[("a.rs", "marker")]);
    lab.repo("known/nested", &[("b.rs", "marker")]);
    lab.repo("other", &[("a.rs", "marker")]);
    for place in ["other", "known/nested", ""] {
        let error = lab.fails(place, &["search", "marker"], 3);
        assert!(error.contains("is not indexed; use rg; registration is the owner's decision"));
        assert!(!error.contains("project add"), "{error}");
    }
    let error = lab.fails("", &["search", "marker", "--project", "absent"], 3);
    assert!(error.contains("registered: known"));
    lab.fails("", &["project", "show", "absent"], 3);
}

#[test]
fn wrong_calls_give_code_2_and_help_has_examples() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    for arguments in [
        &["search"][..],
        &["search", "--limit", "0", "x"],
        &["search", "marker", "--path", "a{b"],
        &["search", "marker", "--path", ""],
        &["search", "->", "!="],
        &["search", "marker", "--threads", "0"],
        &["project", "set", "shop"],
        &["project", "refresh"],
        &["project", "refresh", "shop", "--all"],
        &["unknown"],
        &[],
    ] {
        lab.fails("shop", arguments, 2);
    }
    let version = option_env!("CODE_INDEX_VERSION").unwrap_or("0.1.0");
    assert_eq!(
        lab.ok("", &["--version"]),
        format!("code-index {version}\n")
    );
    for command in [
        "search",
        "project add",
        "project list",
        "project show",
        "project set",
        "project refresh",
        "project remove",
        "prune",
        "doctor",
    ] {
        let mut arguments: Vec<&str> = command.split(' ').collect();
        arguments.push("--help");
        let help = lab.ok("", &arguments);
        assert!(help.contains(&format!("code-index {command}")) && help.contains("Example"));
        assert!(!help.contains("rebuild-segment"));
    }
}

#[test]
fn one_project_never_changes_the_files_of_another() {
    let lab = Lab::with("one", &[("a.rs", "marker one")]);
    lab.project("two", &[("a.rs", "marker two")]);
    for place in ["one", "two"] {
        lab.ok(place, &["search", "marker"]);
    }
    let before = lab.files("two");
    lab.write("home/projects/one/notes.txt", "mine");
    lab.write("one/b.rs", "marker");
    lab.ok("", &["project", "refresh", "one"]);
    lab.ok("", &["project", "set", "one", "--exclude", "b.rs"]);
    lab.ok("", &["project", "remove", "one"]);
    lab.ok("", &["prune"]);
    assert_eq!(lab.files("two"), before);
    assert_eq!(lab.names("one"), ["notes.txt"]);
    assert!(lab.home().join("projects/one/lock").exists());
    assert!(lab.path("one/a.rs").exists());
    lab.fails("one", &["search", "marker"], 3);
}

#[test]
fn set_rebuilds_with_new_rules_and_erases_the_old_text() {
    let lab = Lab::with(
        "shop",
        &[("src/a.rs", "marker"), ("vendor/b.rs", "marker hiddenword")],
    );
    let search = || lab.ok("shop", &["search", "marker"]);
    assert_eq!(found(&search()), ["src/a.rs", "vendor/b.rs"]);
    let has_word = || {
        let bytes = std::fs::read(lab.segment("shop")).unwrap();
        bytes.windows(9).any(|part| part == b"vendor/b.")
    };
    assert!(has_word());
    lab.ok("", &["project", "set", "shop", "--exclude", "vendor"]);
    assert!(!has_word());
    assert_eq!(found(&search()), ["src/a.rs"]);
    let show = lab.ok("", &["project", "show", "shop"]);
    assert!(show.contains("include and exclude rules: 1") && show.contains("vendor"));
    lab.ok(
        "",
        &[
            "project",
            "set",
            "shop",
            "--exclude",
            "",
            "--include",
            "vendor",
        ],
    );
    assert_eq!(found(&search()), ["vendor/b.rs"]);
    lab.ok("", &["project", "set", "shop", "--include", ""]);
    assert_eq!(found(&search()), ["src/a.rs", "vendor/b.rs"]);
}

#[test]
fn a_moved_project_is_found_again_after_relocate() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.project("other", &[("a.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    std::fs::rename(lab.path("shop"), lab.path("moved")).unwrap();
    lab.fails("moved", &["search", "marker"], 3);
    let error = lab.fails("", &["search", "marker", "--project", "shop"], 4);
    assert!(error.contains("--relocate"));
    assert!(lab.ok("", &["project", "list"]).contains("missing"));
    let before = lab.names("shop");
    assert!(lab.ok("", &["prune"]).contains("kept shop"));
    assert_eq!(lab.names("shop"), before);
    assert!(lab.ok("", &["doctor"]).contains("warning"));
    let refresh = lab.run("", &["project", "refresh", "--all"]);
    assert_eq!(refresh.code, 4);
    assert!(refresh.out.contains("other: indexes rebuilt: 1"));
    assert!(refresh.err.contains("1 of 2 projects"));

    let relocate = |path| ["project", "set", "shop", "--relocate", path];
    lab.fails("", &relocate("other"), 2);
    lab.fails("", &relocate("home"), 2);
    lab.ok("", &relocate("moved"));
    assert!(lab.names("shop").is_empty());
    assert_eq!(found(&lab.ok("moved", &["search", "marker"])), ["a.rs"]);
}

#[test]
fn prune_deletes_only_worktrees_that_git_forgot() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.git("shop", &["worktree", "add", "-q", "--detach", "../linked"]);
    for place in ["shop", "linked"] {
        lab.ok(place, &["search", "marker"]);
    }
    assert_eq!(lab.names("shop").len(), 2);
    assert!(lab.ok("", &["prune"]).contains("Deleted 0 files"));
    std::fs::remove_dir_all(lab.path("linked")).unwrap();
    assert!(lab.ok("", &["prune"]).contains("git worktree prune"));
    assert_eq!(lab.names("shop").len(), 2);
    lab.git("shop", &["worktree", "prune"]);
    assert!(
        lab.ok("", &["prune", "--dry-run"])
            .contains("Would delete 1 files")
    );
    assert_eq!(lab.names("shop").len(), 2);
    assert!(lab.ok("", &["prune"]).contains("Deleted 1 files"));
    assert_eq!(lab.names("shop").len(), 1);
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])), ["a.rs"]);
}

#[test]
fn a_damaged_or_newer_registry_is_never_modified() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    let segments = lab.files("shop");
    let good = std::fs::read_to_string(lab.path(REGISTRY)).unwrap();
    let common = lab.path("shop/.git").display().to_string();
    let tampered = [
        "{".to_owned(),
        String::new(),
        "[]".to_owned(),
        good.replace("\"shop\"", "\"..\""),
        good.replace("\"shop\"", "\"../../shop\""),
        good.replace(&common, "relative/.git"),
        good.replace("\"include\"", "\"unknown\""),
        good.replace("\"version\": 1", "\"version\": 0"),
        good.replace("\"version\": 1", "\"version\": 2"),
        "{\"version\": 7, \"other\": {}}".to_owned(),
    ];
    for text in tampered {
        assert_ne!(text, good);
        lab.write(REGISTRY, &text);
        for arguments in [
            &["search", "marker"][..],
            &["project", "add"],
            &["project", "list"],
            &["project", "remove", "shop"],
            &["project", "refresh", "--all"],
            &["prune"],
        ] {
            let error = lab.fails("shop", arguments, 4);
            assert!(error.contains("registry"), "{error}");
        }
        assert_eq!(lab.run("", &["doctor"]).code, 4);
        assert_eq!(std::fs::read_to_string(lab.path(REGISTRY)).unwrap(), text);
        assert_eq!(lab.files("shop"), segments);
    }
}

#[test]
fn links_in_the_data_directory_are_refused() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.project("other", &[("a.rs", "marker")]);
    lab.ok("other", &["search", "marker"]);
    let before = lab.files("other");
    symlink("other", lab.home().join("projects/shop")).unwrap();
    for arguments in [
        &["search", "marker"][..],
        &["project", "refresh", "shop"],
        &["project", "remove", "shop"],
    ] {
        assert!(lab.fails("shop", arguments, 4).contains("link"));
    }
    lab.ok("", &["prune"]);
    assert_eq!(lab.files("other"), before);

    std::fs::rename(lab.home(), lab.path("real")).unwrap();
    symlink("real", lab.home()).unwrap();
    for arguments in [&["search", "marker"][..], &["project", "list"], &["prune"]] {
        assert!(lab.fails("other", arguments, 4).contains("link"));
    }
    assert_eq!(lab.run("", &["doctor"]).code, 4);
}

#[test]
fn doctor_prints_the_version_of_the_program() {
    let lab = Lab::new();
    let version = lab.ok("", &["--version"]);
    let report = lab.ok("", &["doctor"]);
    let expected = format!("{}, segment format", version.trim());
    assert!(report.contains(&expected), "{version}{report}");
}

#[test]
fn doctor_reports_a_healthy_state_and_an_empty_one() {
    let lab = Lab::with("shop", &[("a.rs", "marker"), ("id_rsa", "x"), ("b", "\0")]);
    lab.ok("shop", &["search", "marker"]);
    let report = lab.ok("", &["doctor"]);
    assert!(report.contains("usable indexes: 1") && !report.contains("warning"));
    let show = lab.ok("", &["project", "show", "shop"]);
    for part in [
        "index 2 files",
        "binary file: 1",
        "name of a secret file: 1",
        "id_rsa",
    ] {
        assert!(show.contains(part), "{show}");
    }
    let empty = Lab::new();
    assert!(empty.ok("", &["doctor"]).contains("does not exist yet"));
    assert!(empty.ok("", &["project", "list"]).contains("No projects"));
    empty.ok("", &["prune"]);
    assert!(!empty.home().exists());
}
