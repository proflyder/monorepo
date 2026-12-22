use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use code_index_core::source::git;
use code_index_core::{Segment, segment, text};

use super::admin::{describe, megabytes};
use super::print;
use crate::failure::{Failure, Result};
use crate::home::{FileKind, Home, Lock, SegmentFile, copy_key, remove_if_present};
use crate::indexer::{CopyState, WAIT, copies, lock_path, state};
use crate::registry::{ProjectId, Registry};
use crate::render::clean;

fn project_dirs(home: &Home) -> Result<BTreeSet<ProjectId>> {
    let dir = home.projects();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(Failure::io(&dir)(error)),
    };
    Ok(entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect())
}

pub(super) fn prune(home: &Home, dry_run: bool) -> Result<()> {
    let mut output = String::new();
    let (mut count, mut bytes) = (0, 0);
    Registry::load(home)?;
    for id in project_dirs(home)? {
        let dir = home.project(&id)?;
        let _lock = if dry_run {
            None
        } else {
            Some(Lock::take(&lock_path(&dir), WAIT)?)
        };
        let registry = Registry::load(home)?;
        let known: Option<BTreeSet<String>> = match registry.projects.get(&id) {
            None => Some(BTreeSet::new()),
            Some(project) => {
                let place = clean(&project.root.display().to_string());
                if state(&project.root, &project.common_dir) == CopyState::Present {
                    let copies = copies(project).map_err(Failure::io(&project.common_dir))?;
                    for root in &copies[1..] {
                        if state(root, &project.common_dir) == CopyState::Missing {
                            let root = clean(&root.display().to_string());
                            let _ = writeln!(
                                output,
                                "kept {id}: worktree {root} is missing; if it is gone for good, run git worktree prune first"
                            );
                        }
                    }
                    Some(copies.iter().map(|root| copy_key(root)).collect())
                } else {
                    let _ = writeln!(
                        output,
                        "kept {id}: {place} is missing or not mounted; if it is gone for good, run: code-index project remove {id}"
                    );
                    None
                }
            }
        };
        let Some(known) = known else { continue };
        for file in SegmentFile::list(&dir).map_err(Failure::io(&dir))? {
            let is_abandoned = file.kind == FileKind::Temporary && file.is_own_version();
            if known.contains(&file.copy) && !is_abandoned {
                continue;
            }
            count += 1;
            bytes += file.bytes();
            if !dry_run {
                remove_if_present(&file.path).map_err(Failure::io(&file.path))?;
            }
        }
    }
    let verb = if dry_run { "Would delete" } else { "Deleted" };
    let _ = writeln!(output, "{verb} {count} files, {}.", megabytes(bytes));
    print(&output)
}

#[derive(Default)]
struct Diagnosis {
    output: String,
    problems: usize,
}

impl Diagnosis {
    fn line(&mut self, mark: &str, text: &str) {
        let _ = writeln!(self.output, "{mark:<8} {}", clean(text));
    }

    fn ok(&mut self, text: &str) {
        self.line("ok", text);
    }

    fn warn(&mut self, text: &str) {
        self.line("warning", text);
    }

    fn problem(&mut self, text: &str) {
        self.problems += 1;
        self.line("problem", text);
    }
}

pub(super) fn doctor(home: Result<Home>) -> Result<()> {
    let mut report = Diagnosis::default();
    report.ok(&format!(
        "code-index {}, segment format {}, word rules {}",
        env!("CARGO_PKG_VERSION"),
        segment::FORMAT_VERSION,
        text::VERSION
    ));
    match git(Path::new("/"), "version", &["version"]) {
        Ok(version) => report.ok(String::from_utf8_lossy(&version).trim()),
        Err(error) => report.problem(&format!("{error}; install git")),
    }
    match home {
        Ok(home) => check_home(&home, &mut report),
        Err(failure) => report.problem(&failure.message),
    }
    print(&report.output)?;
    if report.problems > 0 {
        return Err(Failure::failed(format!(
            "problems found: {}",
            report.problems
        )));
    }
    Ok(())
}

fn check_home(home: &Home, report: &mut Diagnosis) {
    let place = home.dir().display();
    if home.dir().is_dir() {
        report.ok(&format!("data directory {place}"));
        check_access(home.dir(), report);
    } else {
        report.ok(&format!("data directory {place} does not exist yet"));
    }
    let registry = match Registry::load(home) {
        Ok(registry) => registry,
        Err(failure) => return report.problem(&failure.message),
    };
    report.ok(&format!("registered projects: {}", registry.projects.len()));
    for (id, project) in &registry.projects {
        let root = project.root.display();
        match state(&project.root, &project.common_dir) {
            CopyState::Present => report.ok(&format!("{id}: {root}")),
            state => report.warn(&format!(
                "{id}: {root} is {}; mount it, or use project set {id} --relocate <path>, or project remove {id}",
                describe(&state)
            )),
        }
    }
    match project_dirs(home) {
        Ok(ids) => {
            for id in ids {
                if let Err(failure) = check_project(home, &registry, &id, report) {
                    report.problem(&format!("{id}: {}", failure.message));
                }
            }
        }
        Err(failure) => report.problem(&failure.message),
    }
}

#[cfg(unix)]
fn check_access(dir: &Path, report: &mut Diagnosis) {
    use std::os::unix::fs::PermissionsExt;
    let mode = dir.metadata().map_or(0, |meta| meta.permissions().mode());
    if mode & 0o077 != 0 {
        report.warn(&format!(
            "other users can open the data directory; run: chmod 700 {}",
            dir.display()
        ));
    }
}

#[cfg(not(unix))]
const fn check_access(_dir: &Path, _report: &mut Diagnosis) {}

fn check_project(
    home: &Home,
    registry: &Registry,
    id: &ProjectId,
    report: &mut Diagnosis,
) -> Result<()> {
    let dir = home.project(id)?;
    let files = SegmentFile::list(&dir).map_err(Failure::io(&dir))?;
    let known = registry
        .projects
        .get(id)
        .and_then(|project| copies(project).ok())
        .map(|roots| roots.iter().map(|root| copy_key(root)).collect());
    let known: BTreeSet<String> = known.unwrap_or_default();
    let (mut other_versions, mut abandoned, mut usable) = (0, 0, 0);
    for file in &files {
        if !file.is_own_version() {
            other_versions += 1;
        } else if file.kind == FileKind::Temporary || !known.contains(&file.copy) {
            abandoned += 1;
        } else if let Err(error) = Segment::open(&file.path) {
            report.warn(&format!(
                "{id}: {}: {error}; the next search rebuilds it",
                file.path.display()
            ));
        } else {
            usable += 1;
        }
    }
    let bytes = files.iter().map(SegmentFile::bytes).sum();
    if registry.projects.contains_key(id) {
        report.ok(&format!(
            "{id}: usable indexes: {usable}, {}",
            megabytes(bytes)
        ));
    }
    if other_versions > 0 {
        report.warn(&format!(
            "{id}: {other_versions} files belong to another version of code-index and are left alone"
        ));
    }
    if abandoned > 0 {
        report.warn(&format!(
            "{id}: {abandoned} files belong to no working copy or to an unfinished build; run: code-index prune"
        ));
    }
    Ok(())
}
