use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use node_testing::archive::zip;
use owner_node::control::Background;
use windows_owner::job::{Breakaway, Job};

use crate::{Lab, eventually, prepare, tree};

pub const AGENT: &str = "claude.exe";
const LIST: &str = "Get-Process | Where-Object Path | ForEach-Object { \"$($_.Id) $($_.Path)\" }";

pub fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries = vec![("t3-1/", None)];
    entries.extend(files.iter().map(|&(name, content)| (name, Some(content))));
    zip(&entries)
}

pub const fn control(lab: &Lab) -> Background<'_> {
    Background(&lab.root)
}

pub const fn variables(_: &Path) -> [(&'static str, PathBuf); 0] {
    []
}

fn enter_a_terminal() {
    static TERMINAL: LazyLock<Job> = LazyLock::new(|| {
        let job = Job::ending_with_its_handle(Breakaway::Allowed).expect("terminal");
        job.hold_this_process().expect("terminal");
        job
    });
    LazyLock::force(&TERMINAL);
}

pub fn end(process: u32) {
    let status = Command::new("taskkill")
        .args(["/f", "/pid", &process.to_string()])
        .status();
    assert!(status.expect("taskkill").success());
}

pub fn contained(_: &str, body: impl FnOnce(&Lab)) {
    enter_a_terminal();
    let directory = tempfile::tempdir().expect("lab");
    let folder: PathBuf = directory.path().to_owned();
    prepare(&folder);
    let before = tree(&folder);
    body(&Lab::new(folder.clone()));
    assert!(
        eventually(|| processes(&folder).is_empty()),
        "processes stay: {:?}",
        processes(&folder)
    );
    assert_eq!(
        tree(&folder).into_keys().collect::<Vec<_>>(),
        before.into_keys().collect::<Vec<_>>(),
        "files stay"
    );
}

#[must_use]
pub fn processes(lab: &Path) -> Vec<String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", LIST])
        .output()
        .expect("list");
    assert!(output.status.success(), "the processes cannot be listed");
    let lab = format!(r"{}\", lab.display()).to_lowercase();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.to_lowercase().contains(&lab))
        .map(str::to_owned)
        .collect()
}
