use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use super::setup::{Lab, found, ran};

const SANDBOX: &str = "/usr/bin/sandbox-exec";
const READ_ONLY: &str = "(version 1)(allow default)(deny file-write*)\
(allow file-write* (literal \"/dev/null\"))(deny network*)";
const NO_CHILDREN: &str = "(version 1)(allow default)(deny process-fork)";

fn has_sandbox() -> bool {
    Command::new(SANDBOX)
        .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn a_read_only_sandbox_can_search_with_and_without_an_index() {
    if !has_sandbox() {
        return;
    }
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    let search = || {
        let wrapper = [SANDBOX, "-p", READ_ONLY];
        let output = lab
            .wrapped("shop", &wrapper, &["search", "marker"])
            .output();
        ran(output.unwrap())
    };
    let ran = search();
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(found(&ran.out), ["a.rs"]);
    assert!(ran.err.contains("searched in memory"));
    assert!(lab.names("shop").is_empty());

    lab.ok("shop", &["search", "marker"]);
    let before = lab.files("shop");
    for name in 0..210 {
        lab.write(&format!("shop/{name}.rs"), "filler");
    }
    lab.write("shop/b.rs", "marker");
    let ran = search();
    assert_eq!((ran.code, ran.err.as_str()), (0, ""));
    assert_eq!(found(&ran.out), ["a.rs", "b.rs"]);
    assert_eq!(lab.files("shop"), before);
}

#[test]
fn a_sandbox_without_child_processes_still_answers() {
    if !has_sandbox() {
        return;
    }
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    lab.ok("shop", &["search", "marker"]);
    std::thread::sleep(std::time::Duration::from_millis(2100));
    lab.ok("", &["project", "refresh", "shop"]);
    for name in 0..210 {
        lab.write(&format!("shop/{name}.rs"), "filler");
    }
    let wrapper = [SANDBOX, "-p", NO_CHILDREN];
    let output = lab
        .wrapped("shop", &wrapper, &["search", "marker"])
        .output();
    let ran = ran(output.unwrap());
    assert_eq!((ran.code, ran.err.as_str()), (0, ""));
    assert_eq!(found(&ran.out), ["a.rs"]);
}

#[test]
fn a_sandbox_without_child_processes_uses_the_known_file_list() {
    if !has_sandbox() {
        return;
    }
    let lab = Lab::with("shop", &[("a.rs", "marker"), ("kept.log", "marker")]);
    lab.git("shop", &["add", "-A"]);
    lab.write("shop/.gitignore", "*.log\n");
    lab.ok("shop", &["search", "marker"]);
    lab.write("shop/b.rs", "marker");
    lab.git("shop", &["add", "-A"]);
    let wrapper = [SANDBOX, "-p", NO_CHILDREN];
    let search = || {
        let command = ["search", "marker"];
        let ran = ran(lab.wrapped("shop", &wrapper, &command).output().unwrap());
        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(ran.err.matches("warning: git failed").count(), 1);
        assert_eq!(ran.err.lines().count(), 1, "{}", ran.err);
        ran.out
    };
    assert_eq!(found(&search()), ["a.rs", "b.rs", "kept.log"]);
    lab.write("shop/.gitignore", "*.log\nb.rs\n");
    assert_eq!(found(&search()), ["a.rs", "kept.log"]);
}

#[test]
fn a_directory_without_write_permission_is_searched_in_memory() {
    let lab = Lab::with("shop", &[("a.rs", "marker")]);
    let set_mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(lab.home(), mode).unwrap();
    };
    set_mode(0o500);
    let is_ignored = std::fs::write(lab.home().join("probe"), "").is_ok();
    let ran = lab.run("shop", &["search", "marker"]);
    set_mode(0o700);
    assert_eq!(found(&ran.out), ["a.rs"]);
    assert!(is_ignored || ran.err.contains("searched in memory"));
}
