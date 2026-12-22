use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::failure::FAILED;
use crate::home::{FileKind, Home, Lock, SegmentFile};
use crate::indexer::{Index, Threads, Work};
use crate::registry::{Project, ProjectId, Registry};
use crate::render::{MAX_LINE, clean_line};
use crate::search::{Kind, kind_of};

#[test]
fn ids_come_from_directory_names() {
    for (name, id) in [
        ("shop", "shop"),
        ("My Shop_2.0", "my-shop-2-0"),
        ("--a--b--", "a-b"),
        ("x\u{44f}y", "x-y"),
    ] {
        let found = ProjectId::from_root(&Path::new("/src").join(name)).unwrap();
        assert_eq!(found.as_str(), id);
    }
    let long = ProjectId::from_root(&PathBuf::from("a".repeat(80))).unwrap();
    assert_eq!(long.as_str().len(), 40);
    for name in ["", "\u{44f}", "..."] {
        assert!(ProjectId::from_root(&Path::new("/src").join(name).join("..")).is_err());
    }
}

#[test]
fn only_generated_names_are_recognised() {
    let dir = tempfile::tempdir().unwrap();
    let own = SegmentFile::new(dir.path(), "0123456789abcdef", 12, FileKind::Segment);
    let names = [
        "0123456789abcdef-f1-t1-g2.seg.bak",
        "0123456789ABCDEF-f1-t1-g2.seg",
        "0123456789abcde-f1-t1-g2.seg",
        "0123456789abcdef-f1-t1-g+2.seg",
        "0123456789abcdef-f1-t1-g.seg",
        "0123456789abcdef-f1-t1-g2-x.seg",
        "0123456789abcdef-f1-t1-g1234567890123456.seg",
        "notes.txt",
        "lock",
    ];
    for name in names {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    std::fs::write(&own.path, "").unwrap();
    let older = SegmentFile::new(dir.path(), "0123456789abcdef", 9, FileKind::Segment);
    std::fs::write(&older.path, "").unwrap();
    assert_eq!(SegmentFile::list(dir.path()).unwrap(), [own, older]);
}

#[test]
fn rebuild_thresholds() {
    const NEW: Duration = Duration::from_secs(1);
    const OLD: Duration = Duration::from_secs(60);
    let work = Work {
        files: 10_000,
        ..Work::default()
    };
    assert!(!work.needs_rebuild(OLD));
    let changed = |files, changed| Work {
        files,
        changed,
        ..Work::default()
    };
    assert!(!changed(10_000, 500).needs_rebuild(OLD));
    assert!(changed(10_000, 501).needs_rebuild(NEW));
    assert!(!changed(100, 200).needs_rebuild(OLD));
    assert!(changed(100, 201).needs_rebuild(NEW));
    let rechecked = Work {
        rechecked: 501,
        ..work
    };
    assert!(rechecked.needs_rebuild(OLD) && !rechecked.needs_rebuild(NEW));
    let slow = Work {
        has_slow_check: true,
        ..work
    };
    assert!(slow.needs_rebuild(OLD) && !slow.needs_rebuild(NEW));
    let new_options = Work {
        has_new_options: true,
        ..work
    };
    assert!(new_options.needs_rebuild(NEW));
}

#[test]
fn a_first_search_waits_only_for_the_given_time() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    let id: ProjectId = "shop".parse().unwrap();
    let project = Project {
        root: dir.path().into(),
        common_dir: dir.path().join(".git"),
        include: Vec::new(),
        exclude: Vec::new(),
    };
    Registry::update(&home, |registry| {
        registry.projects.insert(id.clone(), project.clone());
        Ok(())
    })
    .unwrap();
    let wait = Duration::from_millis(200);
    let index = Index::new(&home, &id, &project, dir.path().into(), Threads(None))
        .unwrap()
        .wait_at_most(wait);
    let lock = Lock::try_take(&home.project(&id).unwrap().join("lock"))
        .unwrap()
        .unwrap();
    let start = Instant::now();
    let failure = index
        .ask(|_| -> code_index_core::Result<((), Work)> { panic!("no index to ask") })
        .unwrap_err();
    assert!(start.elapsed() >= wait);
    assert_eq!(failure.code, FAILED);
    assert!(failure.message.contains("use rg"));
    drop(lock);
}

#[test]
fn kinds_of_files() {
    for (path, kind) in [
        ("src/lease.rs", Kind::Code),
        ("src/contest.rs", Kind::Code),
        ("src/latest/a.rs", Kind::Code),
        ("tests/a.rs", Kind::Test),
        ("a_test.py", Kind::Test),
        ("a.test.mjs", Kind::Test),
        ("a.spec.ts", Kind::Test),
        ("app/src/androidTest/A.kt", Kind::Test),
        ("LeaseTests.kt", Kind::Test),
        ("tests/README.md", Kind::Document),
        ("notes.TXT", Kind::Document),
        ("md", Kind::Code),
    ] {
        assert_eq!(kind_of(path), kind, "{path}");
    }
}

#[test]
fn lines_are_cut_between_characters() {
    assert_eq!(clean_line(b" \ta\tb \r"), "a b");
    let exact = "\u{44f}".repeat(MAX_LINE);
    assert_eq!(clean_line(exact.as_bytes()), exact);
    let cut = clean_line("\u{1f980}".repeat(200_000).as_bytes());
    assert_eq!(cut.chars().count(), MAX_LINE);
    assert!(cut.ends_with("\u{1f980}\u{2026}"));
}
