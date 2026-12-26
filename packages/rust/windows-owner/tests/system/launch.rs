use std::path::Path;
use std::time::Instant;

use windows_owner::job::{Breakaway, Job};

use crate::support::{Lines, SOON, Watched, probe};

struct Report {
    process: Watched,
    ends_with_its_job: bool,
}

fn launch(terminal: &Job, report: &Path) -> String {
    let report = report.to_str().expect("path");
    let mut launcher = terminal
        .spawn(&mut probe(&["launch", report]))
        .expect("launcher");
    let mut lines = Lines::of(&mut launcher);
    let answer = lines.next();
    let started = Instant::now();
    assert_eq!(lines.next(), "");
    assert!(
        started.elapsed() < SOON,
        "the program holds the output of the terminal"
    );
    assert!(launcher.wait().expect("launcher").success());
    answer
}

fn read(report: &Path) -> Report {
    let started = Instant::now();
    while !report.exists() {
        assert!(started.elapsed() < SOON, "no report");
        std::thread::yield_now();
    }
    let text = std::fs::read_to_string(report).expect("report");
    let (process, held) = text.split_once(' ').expect("two words");
    Report {
        process: Watched::new(process.parse().expect("process number")),
        ends_with_its_job: held.parse().expect("answer"),
    }
}

#[test]
fn a_program_outlives_a_terminal_that_allows_it() {
    let directory = tempfile::tempdir().expect("directory");
    let report = directory.path().join("report");
    let terminal = Job::ending_with_its_handle(Breakaway::Allowed).expect("terminal");
    assert_eq!(launch(&terminal, &report), "launched");
    let report = read(&report);
    drop(terminal);
    assert!(!report.ends_with_its_job);
    assert!(report.process.is_running());
}

#[test]
fn a_terminal_that_keeps_its_programs_is_reported() {
    let directory = tempfile::tempdir().expect("directory");
    let report = directory.path().join("report");
    let terminal = Job::ending_with_its_handle(Breakaway::Refused).expect("terminal");
    assert_eq!(launch(&terminal, &report), "kept");
    assert!(!report.exists());
}
