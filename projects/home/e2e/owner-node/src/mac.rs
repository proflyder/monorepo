use std::path::{Path, PathBuf};
use std::process::Command;

use node_testing::archive::archive;
use owner_node::system::process::signal;
use rustix::process::Signal;
use tar::EntryType;

use crate::{Lab, eventually, prepare, tree};

pub const AGENT: &str = "claude";
const LAB: &str = "OWNER_NODE_E2E_LAB";

pub fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = vec![("t3-1", EntryType::Directory, &b""[..])];
    entries.extend(
        files
            .iter()
            .map(|&(name, content)| (name, EntryType::Regular, content)),
    );
    archive(&entries)
}

pub fn end(process: u32) {
    signal(process, Signal::KILL);
}

const NO_ACCOUNTS: &str =
    r#"(deny mach-lookup (global-name-prefix "com.apple.system.opendirectoryd"))"#;

fn profile(lab: &Path) -> String {
    let lab = lab.display();
    format!(
        r#"(version 1)
(allow default)
(deny file-write*)
(allow file-write*
  (subpath "{lab}/home/AgentHub") (subpath "{lab}/tmp")
  (literal "/dev/null") (literal "/dev/ptmx") (regex #"^/dev/tty"))
(allow process-exec (literal "/bin/ps") (with no-sandbox))
(deny network-outbound (remote ip))
(allow network-outbound (remote ip "localhost:*"))"#
    )
}

pub fn contained(test: &str, body: impl FnOnce(&Lab)) {
    contained_by(test, "", body);
}

pub fn contained_without_accounts(test: &str, body: impl FnOnce(&Lab)) {
    contained_by(test, NO_ACCOUNTS, body);
}

fn contained_by(test: &str, rules: &str, body: impl FnOnce(&Lab)) {
    if let Some(folder) = std::env::var_os(LAB) {
        let folder = PathBuf::from(folder);
        for outside in ["outside", "home/outside", "agents/outside"] {
            assert!(
                std::fs::write(folder.join(outside), "").is_err(),
                "the sandbox does not hold"
            );
        }
        body(&Lab::new(folder));
        return;
    }
    let directory = tempfile::Builder::new()
        .prefix("hub")
        .tempdir_in("/private/tmp")
        .expect("lab");
    let lab = directory.path();
    prepare(lab);
    std::fs::write(lab.join("home/.zprofile"), "profile").expect("write");
    let before = tree(lab);
    let status = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &format!("{}\n{rules}", profile(lab))])
        .arg(std::env::current_exe().expect("test"))
        .args(["--exact", test, "--nocapture"])
        .env(LAB, lab)
        .env("HOME", lab.join("home"))
        .env("TMPDIR", lab.join("tmp"))
        .status()
        .expect("sandbox");
    let left = processes_after(lab, status.success());
    assert!(status.success(), "the contained test failed");
    assert!(left.is_empty(), "processes stay: {left:?}");
    assert_eq!(tree(lab), before, "files stay");
}

fn processes_after(lab: &Path, succeeded: bool) -> Vec<String> {
    if succeeded && eventually(|| processes(lab).is_empty()) {
        return Vec::new();
    }
    let left = processes(lab);
    for line in &left {
        let id = line.split_whitespace().next().map(str::parse);
        if let Some(Ok(id)) = id {
            end(id);
        }
    }
    left
}

#[must_use]
pub fn processes(lab: &Path) -> Vec<String> {
    let output = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,stat=,command="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains(&format!("{}/", lab.display())))
        .map(str::to_owned)
        .collect()
}
