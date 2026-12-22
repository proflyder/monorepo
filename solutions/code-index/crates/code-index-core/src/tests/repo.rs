use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tempfile::TempDir;

use crate::{
    Changes, Delta, FileHit, Options, Postings, Query, Ranked, Segment, Source, build, top_files,
};

pub(super) const EVERYTHING: usize = 100_000;

pub(super) struct Repo {
    dir: TempDir,
    builds: usize,
}

impl Repo {
    pub(super) fn new() -> Self {
        let repo = Self {
            dir: tempfile::tempdir().unwrap(),
            builds: 0,
        };
        std::fs::create_dir(repo.root()).unwrap();
        repo.git(&["init", "-q"]);
        repo
    }

    pub(super) fn with(files: &[(&str, &str)]) -> Self {
        let repo = Self::new();
        for (path, text) in files {
            repo.write(path, text);
        }
        repo
    }

    pub(super) fn root(&self) -> PathBuf {
        self.dir.path().join("copy")
    }

    pub(super) fn outside(&self) -> &Path {
        self.dir.path()
    }

    pub(super) fn path(&self, path: &str) -> PathBuf {
        self.root().join(path)
    }

    pub(super) fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let full = self.path(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    pub(super) fn remove(&self, path: &str) {
        std::fs::remove_file(self.path(path)).unwrap();
    }

    pub(super) fn rename(&self, from: &str, to: &str) {
        let to = self.path(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(self.path(from), to).unwrap();
    }

    pub(super) fn git(&self, arguments: &[&str]) -> String {
        git_in(&self.root(), arguments)
    }

    pub(super) fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "step"]);
    }

    pub(super) fn git_files(&self) -> Vec<String> {
        let output = self.git(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]);
        let mut files: Vec<String> = output
            .split('\0')
            .filter(|path| {
                self.path(path)
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file())
            })
            .map(String::from)
            .collect();
        files.sort_unstable();
        files.dedup();
        files
    }

    pub(super) fn source(&self) -> Source {
        let mut source = Source::open(&self.root(), &Options::default()).unwrap();
        source.trust_timestamps();
        source
    }

    pub(super) fn index(&mut self, source: &Source) -> Segment {
        let path = self.segment_path();
        build(source, &path).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        Segment::open(&path).unwrap()
    }

    pub(super) fn segment_path(&mut self) -> PathBuf {
        self.builds += 1;
        self.dir.path().join(format!("{}.segment", self.builds))
    }
}

pub(super) fn git_in(root: &Path, arguments: &[&str]) -> String {
    let identity = [
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let output = Command::new("git")
        .current_dir(root)
        .args(identity)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub(super) fn search_changes(
    source: &Source,
    segment: Option<&Segment>,
    changes: Changes,
    text: &str,
    limit: usize,
) -> Vec<FileHit> {
    let query = Query::new(text);
    let delta = Delta::build(source, segment, changes, &query).unwrap();
    let postings = Postings::read(segment, &delta, &query).unwrap();
    let mut ranked = top_files(segment, &delta, &postings, &[limit], |_| Some(0));
    ranked.groups.remove(0)
}

pub(super) fn search(
    source: &Source,
    segment: Option<&Segment>,
    text: &str,
    limit: usize,
) -> Vec<FileHit> {
    search_changes(
        source,
        segment,
        source.changes(segment).unwrap(),
        text,
        limit,
    )
}

pub(super) fn search_files(source: &Source, segment: Option<&Segment>, text: &str) -> Ranked {
    let query = Query::new(text);
    let changes = source.changes(segment).unwrap();
    let delta = Delta::build(source, segment, changes, &query).unwrap();
    let postings = Postings::read(segment, &delta, &query).unwrap();
    top_files(segment, &delta, &postings, &[5, EVERYTHING], |path| {
        Some(usize::from(
            Path::new(path)
                .extension()
                .is_some_and(|extension| extension == "md"),
        ))
    })
}

pub(super) fn paths(hits: &[FileHit]) -> Vec<&str> {
    let mut paths: Vec<&str> = hits.iter().map(|hit| hit.path.as_str()).collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}
