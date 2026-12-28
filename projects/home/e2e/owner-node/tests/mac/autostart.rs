use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};

use owner_node::launch::own_program;
use owner_node::layout::LOGS;
use owner_node::process::Process;
use owner_node::record::Record;
use owner_node_e2e::{FakeLaunchd, Lab, contained, end, eventually, processes};

const ALL_PARTS: usize = 5;

fn installed(lab: &Lab) {
    let (address, key) = Lab::unreachable_relay();
    lab.install("0.1.0", &lab.config(address, key));
}

fn supervisors(lab: &Lab) -> usize {
    let supervises = |line: &&String| line.ends_with(" supervise");
    processes(&lab.folder).iter().filter(supervises).count()
}

fn parent(process: &Process) -> u32 {
    let output = Command::new("/bin/ps")
        .args(["-o", "ppid=", "-p", &process.id.to_string()])
        .output()
        .expect("ps");
    let text = String::from_utf8(output.stdout).expect("text");
    text.trim().parse().expect("number")
}

fn supervisor(lab: &Lab) -> Process {
    lab.record().supervisor.expect("supervisor")
}

fn is_whole(record: &Record) -> bool {
    let running = record.parts.values().filter(|part| part.process.is_some());
    running.count() == ALL_PARTS
}

fn comes_back_after(lab: &Lab, before: &Process) {
    let back = eventually(|| {
        let record = lab.record();
        record.supervisor.as_ref().is_some_and(|new| new != before)
            && is_whole(&record)
            && supervisors(lab) == 1
    });
    assert!(back, "{:?} {:?}", lab.record(), processes(&lab.folder));
}

fn assert_kept(lab: &Lab, launchd: &FakeLaunchd<'_>) {
    assert_eq!(parent(&supervisor(lab)), launchd.launcher());
    assert_eq!(supervisors(lab), 1);
}

fn assert_silent(lab: &Lab) {
    assert!(
        eventually(|| processes(&lab.folder).is_empty()),
        "{:?}",
        processes(&lab.folder)
    );
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(processes(&lab.folder).is_empty(), "something came back");
}

#[test]
fn launchd_keeps_a_node_until_it_is_stopped() {
    contained(
        "autostart::launchd_keeps_a_node_until_it_is_stopped",
        |lab| {
            let launchd = FakeLaunchd(lab);
            installed(lab);
            lab.hub(&["status"]).expect("autostart off");
            lab.hub(&["start"]).expect("started");
            assert!(launchd.calls().is_empty(), "launchctl was used");
            let variables = lab.ask_t3("/variables");
            lab.start_agent();
            let refused = lab.hub(&["autostart", "on"]);
            assert!(!refused.succeeded && refused.text.contains("1 agents"));
            assert!(!launchd.file().exists());
            lab.hub(&["autostart", "on", "--force"]).expect("restarted");
            assert_eq!(lab.agents(), 0);
            assert_kept(lab, &launchd);
            assert_eq!(lab.ask_t3("/variables"), variables);
            lab.hub(&["status"]).expect("autostart on");
            lab.hub(&["autostart", "on"]).expect("already");
            let findings = lab.hub(&["self-check"]).text;
            for check in [
                "PASS   the autostart file is as planned",
                "PASS   the launcher is a released one",
                "PASS   launchd keeps the node",
            ] {
                assert!(findings.contains(check), "{findings}");
            }

            lab.hub(&["stop"]).expect("stopped");
            assert!(!launchd.is_loaded());
            assert_silent(lab);
            lab.hub(&["start"]).expect("started");
            assert_kept(lab, &launchd);
            lab.hub(&["remove"]).expect("removed");
            assert!(!launchd.file().exists() && !launchd.is_loaded());
            launchd.forget();
        },
    );
}

#[test]
fn a_kept_node_follows_the_session() {
    contained("autostart::a_kept_node_follows_the_session", |lab| {
        let launchd = FakeLaunchd(lab);
        installed(lab);
        lab.hub(&["autostart", "on"]).expect("stopped now");
        assert!(processes(&lab.folder).is_empty() && !launchd.is_loaded());
        launchd.log_in();
        assert!(eventually(|| is_whole(&lab.record())));
        assert_kept(lab, &launchd);
        lab.hub(&["start"]).expect("already runs");
        lab.start_agent();
        launchd.log_out();
        assert_silent(lab);
        let log = lab.root.path(LOGS).join("supervisor.log");
        let log = std::fs::read_to_string(log).expect("log");
        assert!(log.trim_end().ends_with("the supervisor stops"), "{log}");
        assert_eq!(lab.record(), Record::default());

        launchd.log_in();
        assert!(eventually(|| is_whole(&lab.record())));
        let kept = supervisor(lab);
        lab.hub(&["autostart", "off"]).expect("run on");
        assert_eq!(supervisor(lab), kept);
        end(kept.id);
        assert_silent(lab);
        let calls = launchd.calls();
        lab.hub(&["start"]).expect("started");
        assert_ne!(parent(&supervisor(lab)), launchd.launcher());
        assert_eq!(launchd.calls(), calls, "launchctl was used");
        lab.hub(&["remove"]).expect("removed");
        launchd.forget();
    });
}

#[test]
fn a_refusal_of_launchd_brings_the_node_back() {
    contained(
        "autostart::a_refusal_of_launchd_brings_the_node_back",
        |lab| {
            let launchd = FakeLaunchd(lab);
            installed(lab);
            lab.hub(&["start"]).expect("started");
            lab.hub(&["autostart", "on"]).expect("restarted");
            std::fs::remove_file(lab.root.path("/Agent Hub")).expect("remove");
            std::fs::write(lab.root.path("/Agent Hub"), "other").expect("write");
            let findings = lab.hub(&["self-check"]).text;
            assert!(
                findings.contains("FAIL   the launcher is a released one"),
                "{findings}"
            );
            lab.hub(&["autostart", "on", "--replace-launcher"])
                .expect("restarted");
            lab.hub(&["autostart", "off"]).expect("run on");
            launchd.refuse();
            let refused = lab.hub(&["autostart", "on"]);
            assert!(
                !refused.succeeded && refused.text.contains("autostart is off again"),
                "{}",
                refused.text
            );
            assert!(!launchd.file().exists());
            lab.hub(&["status"]).expect("running   true");
            std::fs::write(launchd.file(), "another folder").expect("write");
            assert!(!lab.hub(&["autostart", "on"]).succeeded);
            lab.hub(&["remove"]).expect("removed");
            assert!(launchd.file().exists(), "a foreign file is gone");
            std::fs::remove_file(launchd.file()).expect("remove");
            launchd.forget();
        },
    );
}

#[test]
fn a_node_that_was_killed_comes_back_once() {
    contained("autostart::a_node_that_was_killed_comes_back_once", |lab| {
        let launchd = FakeLaunchd(lab);
        installed(lab);
        lab.hub(&["autostart", "on"]).expect("stopped now");
        lab.hub(&["start"]).expect("started");
        lab.start_agent();
        let first = supervisor(lab);
        end(first.id);
        comes_back_after(lab, &first);
        assert!(eventually(|| lab.agents() == 0), "an agent stays");
        assert_kept(lab, &launchd);

        let second = supervisor(lab);
        end(launchd.launcher());
        comes_back_after(lab, &second);
        assert_kept(lab, &launchd);

        let mut other = own_program(&lab.root, "supervise")
            .expect("program")
            .command();
        other.env("AGENT_HUB_LAUNCHER", "1").stdout(Stdio::null());
        let status = other.stderr(Stdio::null()).process_group(0).status();
        assert!(!status.expect("supervise").success(), "two supervisors");
        assert_eq!(supervisors(lab), 1);

        lab.hub(&["remove"]).expect("removed");
        launchd.forget();
    });
}

#[test]
fn versions_change_below_the_same_launcher() {
    contained(
        "autostart::versions_change_below_the_same_launcher",
        |lab| {
            let launchd = FakeLaunchd(lab);
            installed(lab);
            lab.hub(&["autostart", "on"]).expect("stopped now");
            lab.update("0.2.0", false, false).expect("update");
            assert_silent(lab);
            lab.hub(&["start"]).expect("started");
            let launcher = std::fs::read(lab.root.path("/Agent Hub")).expect("launcher");
            lab.update("0.3.0", false, false).expect("update");
            assert_kept(lab, &launchd);
            lab.update("0.4.0", true, false).expect_err("broken");
            assert_kept(lab, &launchd);
            lab.hub(&["rollback", "--discard-newer-history"])
                .expect("0.2.0");
            assert_kept(lab, &launchd);
            let after = std::fs::read(lab.root.path("/Agent Hub")).expect("launcher");
            assert_eq!(after, launcher);

            lab.hub(&["remove"]).expect("removed");
            launchd.forget();
        },
    );
}
