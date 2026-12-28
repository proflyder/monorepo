#![cfg(target_os = "macos")]

mod assistant;
mod autostart;
mod backup;

use std::process::Command;

use agent_hub_e2e::relay::RelayProcess;
use owner_node::launch::own_program;
use owner_node::layout::{ASSISTANT_DIRECTORY, T3_DATA, T3_WORKTREES};
use owner_node::record::Record;
use owner_node_e2e::{Lab, contained, contained_without_accounts, end, eventually, processes};

fn numbers(record: &Record) -> Vec<Option<u32>> {
    let parts = record.parts.values();
    parts
        .map(|part| part.process.as_ref().map(|process| process.id))
        .collect()
}

#[test]
fn the_parts_live_and_die_with_the_supervisor() {
    contained("the_parts_live_and_die_with_the_supervisor", |lab| {
        let (address, key) = Lab::unreachable_relay();
        lab.install("0.1.0", &lab.config(address, key));
        assert!(
            processes(&lab.folder).is_empty(),
            "an install starts nothing"
        );

        let terminal = Command::new("/usr/bin/script")
            .args(["-q", "/dev/null", "/bin/sh", "-c", "\"$1\" start", "sh"])
            .arg(lab.command())
            .output()
            .expect("terminal");
        let shown = String::from_utf8_lossy(&terminal.stdout).into_owned();
        assert!(shown.contains("started"), "{shown}");
        let first = lab.record();
        assert_eq!(numbers(&first).iter().flatten().count(), 5);
        lab.hub(&["start"]).expect("already runs");
        assert_eq!(lab.record().supervisor, first.supervisor);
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
        let known = eventually(|| lab.record().family.len() == numbers(&first).len() + 1);
        assert!(known, "{:?}", lab.record());
        let supervisor = lab.record().supervisor.expect("supervisor");
        end(supervisor.id);
        assert!(
            eventually(|| processes(&lab.folder).is_empty()),
            "{:?}",
            processes(&lab.folder)
        );

        lab.hub(&["start"]).expect("started");
        lab.start_agent();
        lab.hub(&["stop"]).expect("stopped");
        assert!(eventually(|| processes(&lab.folder).is_empty()));
        lab.hub(&["stop"]).expect("stopped");
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn a_node_from_an_ended_session_says_so() {
    contained_without_accounts("a_node_from_an_ended_session_says_so", |lab| {
        let (address, key) = Lab::unreachable_relay();
        lab.install("0.1.0", &lab.config(address, key));
        lab.hub(&["start"]).expect("started");
        lab.hub(&["status"]).expect("has ended");
        let findings = lab.hub(&["self-check"]).text;
        let of_the_account = |line: &&str| line.contains("account of its owner");
        let finding = findings.lines().find(of_the_account).expect("finding");
        assert!(finding.contains("FAIL"), "{finding}");
        lab.hub(&["remove"]).expect("removed");
    });
}

#[test]
fn a_supervisor_creates_the_folders_an_older_version_did_not_know() {
    contained(
        "a_supervisor_creates_the_folders_an_older_version_did_not_know",
        |lab| {
            let (address, key) = Lab::unreachable_relay();
            lab.install("0.1.0", &lab.config(address, key));
            std::fs::remove_dir_all(lab.root.path(ASSISTANT_DIRECTORY)).expect("remove");
            let supervise = own_program(&lab.root, "supervise").expect("program");
            let mut supervisor = supervise.command().spawn().expect("start");
            assert!(eventually(|| lab.record().session_ended == Some(false)));
            assert!(lab.root.path(ASSISTANT_DIRECTORY).is_dir());
            lab.hub(&["stop"]).expect("stopped");
            supervisor.wait().expect("ended");
            lab.hub(&["remove"]).expect("removed");
        },
    );
}

#[test]
fn a_node_joins_updates_returns_and_goes() {
    contained("a_node_joins_updates_returns_and_goes", |lab| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let relay = runtime.block_on(RelayProcess::start());
        lab.install("0.1.0", &lab.config_for(&relay));
        assert!(!lab.hub(&["joined"]).succeeded);
        let token = runtime.block_on(relay.token()).to_text();
        let joined = lab.hub_with(&["join"], &token);
        assert!(!joined.text.contains(token.as_str()));
        joined.expect("accepted");
        assert!(lab.hub(&["joined"]).succeeded);
        assert!(
            eventually(|| lab.hub(&["self-check"]).succeeded),
            "{}",
            lab.hub(&["self-check"]).text
        );
        lab.hub(&["pair"]).expect("fake-code");
        lab.hub(&["lock"]).expect("");
        lab.hub(&["status"]).expect("locked    true");
        lab.hub(&["unlock"]).expect("");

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
