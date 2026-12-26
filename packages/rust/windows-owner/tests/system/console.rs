use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};

use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, DETACHED_PROCESS};
use windows_owner::console::let_children_be_interrupted;
use windows_owner::job::{Breakaway, Job};

use crate::support::{Lines, SOON, Watched, probe};

const NODE: &str = "process.on('SIGINT', () => { console.log('closing'); setTimeout(() => process.exit(7), 200); }); \
                    setTimeout(() => {}, 120000); console.log('ready');";

fn interrupt(child: &Child) {
    let mut helper = probe(&["interrupt", &child.id().to_string()]);
    assert!(helper.status().expect("helper").success());
}

#[test]
fn ctrl_c_reaches_only_the_child_with_that_hidden_console() {
    let_children_be_interrupted().expect("interrupts");
    let job = Job::ending_with_its_handle(Breakaway::Refused).expect("job");
    let mut child = job.spawn(&mut probe(&["interruptible"])).expect("child");
    let mut neighbour = job
        .spawn(&mut probe(&["interruptible"]))
        .expect("neighbour");
    assert_eq!(Lines::of(&mut child).next(), "ready");
    assert_eq!(Lines::of(&mut neighbour).next(), "ready");
    interrupt(&child);
    assert!(Watched::new(child.id()).ends_within(SOON));
    assert_eq!(child.wait().expect("status").code(), Some(7));
    assert!(Watched::new(neighbour.id()).is_running());
}

#[test]
fn node_closes_in_order_after_ctrl_c() {
    let_children_be_interrupted().expect("interrupts");
    let job = Job::ending_with_its_handle(Breakaway::Refused).expect("job");
    let mut command = Command::new("node");
    command
        .args(["-e", NODE])
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut child = job.spawn(&mut command).expect("node");
    let mut lines = Lines::of(&mut child);
    assert_eq!(lines.next(), "ready");
    interrupt(&child);
    assert_eq!(lines.next(), "closing");
    assert!(Watched::new(child.id()).ends_within(SOON));
    assert_eq!(child.wait().expect("status").code(), Some(7));
}

#[test]
fn input_is_hidden_only_while_it_is_asked_for() {
    for (console, expected) in [(CREATE_NEW_CONSOLE, 8), (DETACHED_PROCESS, 1)] {
        let mut command = probe(&["hide"]);
        let status = command.creation_flags(console.0).status();
        assert_eq!(status.expect("probe").code(), Some(expected));
    }
}
