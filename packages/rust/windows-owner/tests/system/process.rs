use windows_owner::process::{self, Running};

use crate::support::{Lines, SOON, Watched, probe};

#[test]
fn a_process_is_known_by_its_number_and_start() {
    let mut child = probe(&["wait"]).spawn().expect("child");
    assert_eq!(Lines::of(&mut child).next(), "ready");
    let watched = Watched::new(child.id());
    let Some(Running {
        started,
        image_path,
    }) = process::running(child.id()).expect("lookup")
    else {
        panic!("it runs");
    };
    assert!(image_path.ends_with("owner-probe.exe"));
    process::end(child.id(), started + 1).expect("another process");
    assert!(watched.is_running());
    process::end(child.id(), started).expect("end");
    assert!(watched.ends_within(SOON));
    assert_eq!(process::running(child.id()).expect("lookup"), None);
    process::end(child.id(), started).expect("already gone");
}
