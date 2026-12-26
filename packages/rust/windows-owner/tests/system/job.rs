use windows_owner::job::{Breakaway, Job};

use crate::support::{Lines, SOON, Watched, probe};

#[test]
fn closing_a_job_ends_the_program_and_its_children() {
    let job = Job::ending_with_its_handle(Breakaway::Refused).expect("job");
    let other = Job::ending_with_its_handle(Breakaway::Refused).expect("other job");
    let mut bystander = other.spawn(&mut probe(&["wait"])).expect("bystander");
    assert_eq!(Lines::of(&mut bystander).next(), "ready");
    let mut parent = job.spawn(&mut probe(&["family"])).expect("parent");
    let child = Lines::of(&mut parent).next_process();
    assert!(child.is_running());
    drop(job);
    assert!(Watched::new(parent.id()).ends_within(SOON));
    assert!(child.ends_within(SOON));
    assert!(Watched::new(bystander.id()).is_running());
}

#[test]
fn a_killed_supervisor_takes_the_nested_jobs_along() {
    let mut supervisor = probe(&["supervisor"]).spawn().expect("supervisor");
    let mut lines = Lines::of(&mut supervisor);
    let (first, second) = (lines.next_process(), lines.next_process());
    assert!(first.is_running());
    assert!(second.is_running());
    supervisor.kill().expect("kill");
    assert!(first.ends_within(SOON));
    assert!(second.ends_within(SOON));
}

#[test]
fn a_nested_job_ends_without_its_neighbour() {
    let all = Job::ending_with_its_handle(Breakaway::Refused).expect("job");
    let mut supervisor = all.spawn(&mut probe(&["supervisor"])).expect("supervisor");
    let mut neighbour = all.spawn(&mut probe(&["wait"])).expect("neighbour");
    let mut lines = Lines::of(&mut supervisor);
    let (first, second) = (lines.next_process(), lines.next_process());
    supervisor.kill().expect("kill");
    assert!(first.ends_within(SOON));
    assert!(second.ends_within(SOON));
    assert_eq!(Lines::of(&mut neighbour).next(), "ready");
    assert!(Watched::new(neighbour.id()).is_running());
}

#[test]
fn a_job_lists_its_programs_and_can_end_them() {
    let job = Job::ending_with_its_handle(Breakaway::Refused).expect("job");
    let mut parent = job.spawn(&mut probe(&["supervisor"])).expect("parent");
    let mut lines = Lines::of(&mut parent);
    let (first, second) = (lines.next(), lines.next());
    let expected = [
        parent.id(),
        first.parse().expect("number"),
        second.parse().expect("number"),
    ];
    let listed = job.processes().expect("list");
    assert!(expected.iter().all(|process| listed.contains(process)));
    let watched = expected.map(Watched::new);
    job.end().expect("end");
    assert!(watched.iter().all(|process| process.ends_within(SOON)));
    parent.wait().expect("reaped");
    assert_eq!(job.processes().expect("list"), []);
}
