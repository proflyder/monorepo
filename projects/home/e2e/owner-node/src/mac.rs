use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use node_testing::archive::archive;
use owner_node::control::Background;
use owner_node::process::Local;
use owner_node::system::autostart::{Kept, Launchd};
use owner_node::system::layout::LABEL;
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

fn launchctl(lab: &Path) -> PathBuf {
    lab.join("agents/launchctl")
}

pub fn control(lab: &Lab) -> Kept<'_> {
    let launchctl = launchctl(&lab.folder).display().to_string();
    Kept {
        background: Background(&lab.root),
        launchd: Launchd::new(&lab.root, &Local, launchctl),
    }
}

pub fn variables(lab: &Path) -> [(&'static str, PathBuf); 1] {
    [("AGENT_HUB_LAUNCHCTL", launchctl(lab))]
}

pub struct FakeLaunchd<'a>(pub &'a Lab);

impl FakeLaunchd<'_> {
    fn state(&self) -> PathBuf {
        self.0.folder.join("tmp/launchd")
    }

    #[must_use]
    pub fn file(&self) -> PathBuf {
        let folder = self.0.folder.join("home/Library/LaunchAgents");
        folder.join(format!("{LABEL}.plist"))
    }

    fn call(&self, arguments: &[&str]) {
        let status = Command::new(launchctl(&self.0.folder))
            .args(arguments)
            .status();
        assert!(status.expect("launchctl").success(), "{arguments:?}");
    }

    pub fn log_in(&self) {
        self.call(&["bootstrap", "gui/1", &self.file().display().to_string()]);
    }

    pub fn log_out(&self) {
        self.call(&["bootout", "gui/1"]);
    }

    pub fn refuse(&self) {
        std::fs::write(self.state().join("refuses"), "").expect("write");
    }

    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.state().join("job").exists()
    }

    #[must_use]
    pub fn calls(&self) -> String {
        std::fs::read_to_string(self.state().join("calls")).unwrap_or_default()
    }

    #[must_use]
    pub fn launcher(&self) -> u32 {
        let id = std::fs::read_to_string(self.state().join("pid")).expect("pid");
        id.trim().parse().expect("number")
    }

    pub fn forget(self) {
        std::fs::remove_dir_all(self.state()).expect("remove");
    }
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
  (subpath "{lab}/home/AgentHub") (subpath "{lab}/home/Library/LaunchAgents") (subpath "{lab}/tmp")
  (literal "/dev/null") (literal "/dev/ptmx") (regex #"^/dev/tty"))
(allow process-exec (literal "/bin/ps") (with no-sandbox))
(deny process-exec (literal "/bin/launchctl"))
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
    std::fs::create_dir_all(lab.join("home/Library/LaunchAgents")).expect("create");
    let fake = launchctl(lab);
    std::fs::write(&fake, include_str!("launchctl.sh")).expect("write");
    std::fs::set_permissions(&fake, Permissions::from_mode(0o700)).expect("mode");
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
