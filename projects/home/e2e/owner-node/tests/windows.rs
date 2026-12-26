#![cfg(windows)]

use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use owner_node::layout::{CONFIG, LOGS, T3_DATA, T3_WORKTREES, VERSIONS};
use owner_node::record::Record;
use owner_node_e2e::{Lab, contained, end, eventually, processes};
use windows_owner::job::{Breakaway, Job};

const INSIDE: &str = "OWNER_NODE_E2E_INSIDE";
const POLITE: Duration = Duration::from_secs(9);

fn numbers(record: &Record) -> Vec<Option<u32>> {
    let parts = record.parts.values();
    parts
        .map(|part| part.process.as_ref().map(|process| process.id))
        .collect()
}

fn installed(lab: &Lab) {
    let (address, key) = Lab::unreachable_relay();
    lab.install("0.1.0", &lab.config(address, key));
    assert!(
        processes(&lab.folder).is_empty(),
        "an install starts nothing"
    );
}

fn log_of_the_supervisor(lab: &Lab) -> String {
    std::fs::read_to_string(lab.root.path(LOGS).join("supervisor.log")).expect("log")
}

#[test]
fn the_parts_live_and_die_with_the_supervisor() {
    contained("the_parts_live_and_die_with_the_supervisor", |lab| {
        installed(lab);
        lab.hub(&["start"]).expect("started");
        let first = lab.record();
        assert_eq!(numbers(&first).iter().flatten().count(), 5);
        lab.hub(&["start"]).expect("already runs");
        assert_eq!(numbers(&lab.record()), numbers(&first));

        lab.start_agent();
        for part in numbers(&first).into_iter().flatten() {
            end(part);
        }
        let restarted = eventually(|| {
            let record = lab.record();
            record.parts.values().all(|part| part.starts == 2)
                && numbers(&record).iter().all(Option::is_some)
        });
        assert!(restarted, "{:?}", lab.record());
        assert!(eventually(|| lab.agents() == 0), "an agent outlived its T3");
        lab.hub(&["status"]).expect("running   true");

        lab.start_agent();
        end(lab.record().supervisor.expect("supervisor").id);
        assert!(
            eventually(|| processes(&lab.folder).is_empty()),
            "{:?}",
            processes(&lab.folder)
        );

        lab.hub(&["start"]).expect("started");
        lab.start_agent();
        let asked = Instant::now();
        lab.hub(&["stop"]).expect("stopped");
        assert!(asked.elapsed() < POLITE, "the parts had to be forced");
        assert!(processes(&lab.folder).is_empty());
        let log = log_of_the_supervisor(lab);
        assert!(log.contains("the supervisor stops"), "{log}");
        assert!(!log.contains("no Ctrl+C"), "{log}");
        lab.hub(&["stop"]).expect("stopped");
        lab.hub(&["remove"]).expect("removed");
        assert!(!lab.root.base().exists());
    });
}

#[test]
fn the_assistant_comes_and_goes_beside_a_running_t3() {
    let test = "the_assistant_comes_and_goes_beside_a_running_t3";
    contained(test, |lab| {
        installed(lab);
        lab.hub(&["start"]).expect("started");
        let first = numbers(&lab.record());
        for _ in 0..2 {
            lab.hub(&["assistant", "on"]).expect("is on");
        }
        let with_the_assistant = numbers(&lab.record());
        assert_eq!(with_the_assistant.iter().flatten().count(), 7);
        assert!(first.iter().all(|part| with_the_assistant.contains(part)));
        lab.update("0.2.0", false, false).expect("update");
        lab.hub(&["status"]).expect("assistant on");
        let updated = numbers(&lab.record());
        assert_eq!(updated.iter().flatten().count(), 7);
        for _ in 0..2 {
            lab.hub(&["assistant", "off"]).expect("is off");
        }
        let left = numbers(&lab.record());
        assert_eq!(left.iter().flatten().count(), 5);
        assert!(
            left.iter()
                .all(|part| updated.contains(part) || part.is_none())
        );
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn the_checks_see_a_node_without_a_relay() {
    contained("the_checks_see_a_node_without_a_relay", |lab| {
        installed(lab);
        lab.hub(&["start"]).expect("started");
        let checks = lab.hub(&["self-check"]);
        assert!(!checks.succeeded);
        let failed: Vec<_> = checks
            .text
            .lines()
            .filter(|line| line.starts_with("FAIL"))
            .collect();
        assert!(
            failed.iter().all(|line| line.contains("the guard is ready")
                || line.contains("the relay accepted this node")),
            "{failed:?}"
        );
        assert!(checks.text.contains("PASS   only T3 of the hub"));
        assert!(checks.text.contains("PASS   files are as planned"));
        lab.hub(&["pair"]).expect("fake-code");
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn a_node_updates_returns_and_goes() {
    contained("a_node_updates_returns_and_goes", |lab| {
        installed(lab);
        lab.hub(&["start"]).expect("started");
        lab.start_agent();
        let refused = lab
            .update("0.2.0", false, false)
            .expect_err("an agent runs");
        assert!(refused.to_string().contains("1 agents"), "{refused:#}");
        lab.update("0.2.0", false, true).expect("update");
        assert_eq!(lab.agents(), 0);
        let failed = lab.update("0.3.0", true, false).expect_err("broken");
        assert!(
            format!("{failed:#}").contains("version 0.2.0 is back"),
            "{failed:#}"
        );
        lab.hub(&["status"]).expect("version   0.2.0");
        lab.hub(&["rollback", "--discard-newer-history"])
            .expect("0.1.0");
        let database = std::fs::read_to_string(lab.root.path(T3_DATA).join("state.sqlite"));
        assert_eq!(database.expect("database"), "0.1.0\n0.1.0\n");
        assert_eq!(lab.version(), "0.1.0");

        std::fs::create_dir_all(lab.root.path(T3_WORKTREES).join("work")).expect("create");
        assert!(!lab.hub(&["remove"]).succeeded);
        lab.hub(&["status"]).expect("running   true");
        lab.hub(&["remove", "--discard-worktrees"])
            .expect("removed");
        assert!(!lab.root.base().exists());
    });
}

fn start_from(terminal: &Job, command: &mut Command) -> Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = terminal.spawn(command).expect("terminal");
    child.wait_with_output().expect("output")
}

fn hub_start(lab: &Lab) -> Command {
    let mut command = Command::new(lab.command());
    command.arg("start");
    command
}

fn assert_refused(lab: &Lab, output: &Output) {
    let shown =
        String::from_utf8_lossy(&[&output.stdout[..], &output.stderr].concat()).into_owned();
    assert!(
        shown.contains("open an ordinary PowerShell window"),
        "{shown}"
    );
    assert!(!shown.contains("started"), "{shown}");
    assert!(processes(&lab.folder).is_empty());
    assert_eq!(lab.record(), Record::default());
}

#[test]
fn a_node_outlives_a_terminal_that_allows_it() {
    contained("a_node_outlives_a_terminal_that_allows_it", |lab| {
        installed(lab);
        let terminal = Job::ending_with_its_handle(Breakaway::Allowed).expect("terminal");
        let output = start_from(&terminal, &mut hub_start(lab));
        assert!(output.status.success(), "{output:?}");
        drop(terminal);
        lab.hub(&["status"]).expect("running   true");
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn a_terminal_that_keeps_its_programs_is_refused() {
    contained("a_terminal_that_keeps_its_programs_is_refused", |lab| {
        installed(lab);
        let terminal = Job::ending_with_its_handle(Breakaway::Refused).expect("terminal");
        assert_refused(lab, &start_from(&terminal, &mut hub_start(lab)));
        lab.hub(&["remove"]).expect("removed");
    });
}

fn whole(lab: &Lab) -> bool {
    ["/current", "/hub.cmd", "/versions/0.1.0/bin/owner-node.exe"]
        .iter()
        .all(|path| lab.root.path(path).is_file())
}

#[test]
fn a_refused_supervisor_leaves_the_installation_whole() {
    contained(
        "a_refused_supervisor_leaves_the_installation_whole",
        |lab| {
            installed(lab);
            let terminal = Job::ending_with_its_handle(Breakaway::Refused).expect("terminal");
            let output = start_from(&terminal, Command::new(lab.command()).arg("supervise"));
            assert!(!output.status.success(), "{output:?}");
            assert_refused(lab, &output);
            assert!(whole(lab) && lab.root.path(CONFIG).is_file());
            lab.hub(&["remove"]).expect("removed");
        },
    );
}

#[test]
fn only_a_finished_removal_lets_the_command_delete_the_folder() {
    let test = "only_a_finished_removal_lets_the_command_delete_the_folder";
    contained(test, |lab| {
        installed(lab);
        let program = lab.root.path("/versions/0.1.0/bin/owner-node.exe");
        let fake = std::env::var_os("FAKE_T3_BIN").expect("fake");
        std::fs::copy(fake, program).expect("copy");
        assert!(!lab.hub(&["status"]).succeeded);
        assert!(whole(lab), "deleted beside node.json");
        std::fs::remove_file(lab.root.path(CONFIG)).expect("remove");
        assert!(!lab.hub(&["status"]).succeeded);
        assert!(whole(lab), "deleted beside the state");
        for entry in std::fs::read_dir(lab.root.base()).expect("list") {
            let path = entry.expect("entry").path();
            if path.is_dir() && path != lab.root.path(VERSIONS) {
                std::fs::remove_dir_all(path).expect("remove");
            }
        }
        assert!(lab.hub(&["status"]).succeeded);
        assert!(!lab.root.base().exists());
    });
}

#[test]
fn a_terminal_inside_a_job_that_ends_its_programs_is_refused() {
    let test = "a_terminal_inside_a_job_that_ends_its_programs_is_refused";
    if let Some(command) = std::env::var_os(INSIDE) {
        let terminal = Job::ending_with_its_handle(Breakaway::Allowed).expect("terminal");
        let output = start_from(&terminal, Command::new(command).arg("start"));
        print!("{}", String::from_utf8_lossy(&output.stdout));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    contained(test, |lab| {
        installed(lab);
        let outer = Job::ending_with_its_handle(Breakaway::Refused).expect("outer");
        let output = start_from(
            &outer,
            Command::new(std::env::current_exe().expect("test"))
                .args(["--exact", test, "--nocapture"])
                .env(INSIDE, lab.command()),
        );
        assert!(output.status.success(), "{output:?}");
        assert_refused(lab, &output);
        lab.hub(&["remove"]).expect("removed");
    });
}
