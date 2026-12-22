use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::setup::{Lab, found, ran};

fn large(files: usize) -> Lab {
    let lab = Lab::new();
    let text = "some filler words for the index\n".repeat(200);
    let names: Vec<String> = (0..files)
        .map(|name| format!("d{}/f{name}.rs", name % 20))
        .collect();
    let mut files: Vec<_> = names
        .iter()
        .map(|path| (path.as_str(), text.as_str()))
        .collect();
    files.push(("a.rs", "marker"));
    lab.project("shop", &files);
    lab
}

#[test]
fn eight_first_searches_share_one_build() {
    let lab = large(300);
    let children: Vec<_> = (0..8)
        .map(|_| lab.command("shop", &["search", "marker"]).spawn().unwrap())
        .collect();
    for child in children {
        let ran = ran(child.wait_with_output().unwrap());
        assert_eq!((ran.code, ran.err.as_str()), (0, ""));
        assert_eq!(found(&ran.out), ["a.rs"]);
    }
    let names = lab.names("shop");
    assert!(
        names.len() == 1 && names[0].ends_with("-g1.seg"),
        "{names:?}"
    );
}

#[test]
fn searches_succeed_during_rebuilds_and_end_with_code_3_after_remove() {
    let lab = large(100);
    lab.ok("shop", &["search", "marker"]);
    let is_removed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                loop {
                    let was_removed = is_removed.load(Ordering::SeqCst);
                    let ran = lab.run("shop", &["search", "marker"]);
                    if ran.code == 0 {
                        assert!(!was_removed);
                        assert_eq!((found(&ran.out), ran.err.as_str()), (vec!["a.rs"], ""));
                    } else {
                        assert_eq!(ran.code, 3, "{}", ran.err);
                        assert!(ran.err.contains("use rg"));
                        break;
                    }
                }
            });
        }
        for _ in 0..12 {
            lab.ok("", &["project", "refresh", "shop"]);
        }
        lab.ok("", &["project", "remove", "shop"]);
        is_removed.store(true, Ordering::SeqCst);
    });
    assert!(lab.names("shop").is_empty());
}

#[test]
fn a_killed_build_leaves_nothing_behind_after_the_next_one() {
    let lab = large(300);
    let start = || {
        lab.command("", &["project", "refresh", "shop", "--threads", "1"])
            .spawn()
            .unwrap()
    };
    for delay in (0..60).step_by(12) {
        let mut child = start();
        std::thread::sleep(Duration::from_millis(delay));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(found(&lab.ok("shop", &["search", "marker"])), ["a.rs"]);
    }
    let is_unfinished = || lab.names("shop").iter().any(|name| name.ends_with(".tmp"));
    let was_killed_while_writing = (0..50).any(|_| {
        let mut child = start();
        while !is_unfinished() && child.try_wait().unwrap().is_none() {}
        child.kill().unwrap();
        child.wait().unwrap();
        is_unfinished()
    });
    assert!(was_killed_while_writing);
    assert_eq!(found(&lab.ok("shop", &["search", "marker"])), ["a.rs"]);
    lab.ok("", &["project", "refresh", "shop"]);
    assert!(!is_unfinished());
    let name = lab.names("shop")[0].replace(".seg", ".tmp");
    lab.write(&format!("home/projects/shop/{name}"), "abandoned");
    lab.ok("", &["project", "refresh", "shop"]);
    let names = lab.names("shop");
    assert!(names.len() == 1 && names[0].ends_with(".seg"), "{names:?}");
}

#[test]
fn registering_at_once_loses_no_project() {
    let lab = Lab::new();
    let names: Vec<String> = (0..8).map(|name| format!("p{name}")).collect();
    for name in &names {
        lab.repo(name, &[]);
    }
    std::thread::scope(|scope| {
        for name in &names {
            scope.spawn(|| lab.ok(name, &["project", "add"]));
        }
    });
    assert_eq!(lab.ok("", &["project", "list"]).lines().count(), 8);
}
