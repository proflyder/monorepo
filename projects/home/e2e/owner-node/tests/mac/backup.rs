use std::process::Command;

use owner_node::layout::{T3_DATABASE, THREAD_BACKUP};
use owner_node_e2e::{Answer, Lab, contained, contained_without_accounts, eventually};

const SCHEMA: &str = "CREATE TABLE projection_projects (project_id TEXT, title TEXT, workspace_root TEXT, deleted_at TEXT);
CREATE TABLE orchestration_v2_projection_threads (thread_id TEXT, project_id TEXT, title TEXT, created_at TEXT, archived_at TEXT, deleted_at TEXT, payload_json TEXT);
CREATE TABLE orchestration_v2_projection_provider_threads (thread_id TEXT, driver TEXT, payload_json TEXT);
INSERT INTO orchestration_v2_projection_threads VALUES ('t1', 'p1', 'First thread', '2026', NULL, NULL, '{}');";
const HOST_KEY: &str = "ssh-ed25519 AAAA";

fn installed(lab: &Lab) {
    let (address, key) = Lab::unreachable_relay();
    lab.install("0.1.0", &lab.config(address, key));
    lab.hub(&["start"]).expect("started");
    let project = lab.folder.join("agents").display().to_string();
    let output = Command::new("/usr/bin/sqlite3")
        .arg(lab.root.path(T3_DATABASE))
        .arg(format!(
            "{SCHEMA} INSERT INTO projection_projects VALUES ('p1', 'App', '{project}', NULL);"
        ))
        .output()
        .expect("sqlite3");
    assert!(output.status.success(), "{output:?}");
}

fn keys(lab: &Lab) -> (String, String) {
    let terminal = Command::new("/usr/bin/script")
        .args(["-q", "/dev/null", "/bin/sh", "-c"])
        .arg("(sleep 1; echo) | /usr/bin/script -q /dev/null \"$1\" backup keygen")
        .arg("sh")
        .arg(lab.command())
        .output()
        .expect("terminal");
    let shown = String::from_utf8_lossy(&terminal.stdout).into_owned();
    let mut words = shown.split_whitespace();
    let private = words.find(|word| word.starts_with("AGE-SECRET-KEY-"));
    let private = private.expect("private key").to_owned();
    let cleared = shown.split("\x1b[2J\x1b[H\x1b[?1049l").nth(1);
    let cleared = cleared.expect("the screen was not cleared");
    assert!(!cleared.contains(&private));
    let public = cleared
        .split_whitespace()
        .find(|word| word.starts_with("age1"));
    (private, public.expect("public key").to_owned())
}

fn set_up(lab: &Lab, public: &str) {
    let backup = |arguments: &[&str]| lab.hub(&[&["backup"], arguments].concat());
    backup(&["init", "--public-key", public]).expect("ssh-ed25519 ");
    let project = lab.folder.join("agents").display().to_string();
    backup(&["project", "add", &project]).expect("copied from now on");
    let server = ["server", "--address", "127.0.0.1:9", "--host-key", HOST_KEY];
    backup(&server).expect("t3-backup@127.0.0.1:9");
}

fn failure(lab: &Lab) -> Answer {
    lab.hub(&["backup", "status"])
}

fn is_running(lab: &Lab) -> bool {
    let parts = lab.record().parts;
    let mut parts = parts.iter().filter(|(part, _)| part.name() == "backup");
    parts.any(|(_, state)| state.process.is_some())
}

#[test]
fn copies_are_the_choice_of_the_owner_and_their_failure_touches_nothing_else() {
    let test = "backup::copies_are_the_choice_of_the_owner_and_their_failure_touches_nothing_else";
    contained(test, |lab| {
        installed(lab);
        assert!(!lab.hub(&["backup", "on"]).succeeded, "nothing is set up");
        let refused = lab.hub(&["backup", "keygen"]);
        assert!(!refused.succeeded && !refused.text.contains("AGE-"));
        let (private, public) = keys(lab);
        let refused = lab.hub(&["backup", "init", "--public-key", &private]);
        assert!(!refused.succeeded && !refused.text.contains(&private));
        set_up(lab, &public);
        lab.hub_with(&["backup", "check-key"], &private)
            .expect("the key fits");
        lab.hub(&["backup", "plan"]).expect("First thread");
        lab.hub(&["status"]).expect("backup    off");
        assert!(!is_running(lab));

        let before = lab.record();
        lab.hub(&["backup", "on"]).expect("are on");
        assert!(eventually(|| failure(lab).text.contains("refused")));
        let told = failure(lab);
        assert!(!told.succeeded, "{told:?}");
        assert!(eventually(|| is_running(lab)), "{:?}", lab.record());
        lab.hub(&["status"])
            .expect("attention the last attempt failed");
        let checks = lab.hub(&["self-check"]).text;
        let of_the_copies = |line: &&str| line.contains("copies of T3 threads");
        let finding = checks.lines().find(of_the_copies).expect("finding");
        assert!(finding.starts_with("FAIL"), "{finding}");
        lab.hub(&["backup", "off"]).expect("are off");
        assert!(eventually(|| !is_running(lab)));
        assert_eq!(lab.record().parts, before.parts);
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn a_node_from_an_ended_session_says_why_no_copy_leaves() {
    let test = "backup::a_node_from_an_ended_session_says_why_no_copy_leaves";
    contained_without_accounts(test, |lab| {
        installed(lab);
        let (_, public) = keys(lab);
        let refused = lab.hub(&["backup", "init", "--public-key", &public]);
        assert!(!refused.succeeded);
        assert!(refused.text.contains("open it again"), "{}", refused.text);
        lab.hub(&["backup", "status"]).expect("server    none");
        for name in ["sender_ed25519", "sender_ed25519.pub"] {
            let path = lab.root.path(THREAD_BACKUP).join(name);
            std::fs::write(path, HOST_KEY).expect("key");
        }
        set_up(lab, &public);
        lab.hub(&["backup", "on"]).expect("are on");
        assert!(eventually(|| failure(lab).text.contains("login session")));
        lab.hub(&["remove"]).expect("removed");
    });
}
