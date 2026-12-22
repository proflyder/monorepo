use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use code_index_core::{Error, Options, Segment, Source, WorkingCopy, linked_copies};
use rayon::ThreadPool;

use crate::failure::{Failure, NOT_INDEXED, Result};
use crate::home::{
    FileKind, HOME_VARIABLE, Home, Lock, SegmentFile, busy, copy_key, pause, remove_if_present,
    sync_dir,
};
use crate::registry::{Project, ProjectId, Registry};

pub const REBUILD_COMMAND: &str = "rebuild-segment";
pub const WAIT: Duration = Duration::from_secs(30);
const BUILD_THREADS: usize = 8;
const SEARCH_THREADS: usize = 4;
const MIN_CHANGED: usize = 200;
const CHANGED_SHARE: usize = 20;
const SETTLED: Duration = Duration::from_secs(3);
const MAX_BUILDS: usize = 2;
const MAX_RETRIES: usize = 50;

#[derive(Debug, Clone, Copy)]
pub struct Threads(pub Option<usize>);

impl Threads {
    fn count(self, most: usize) -> usize {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        most.min(cores).min(self.0.unwrap_or(most)).max(1)
    }

    pub fn search_pool(self) -> Result<ThreadPool> {
        pool(self.count(SEARCH_THREADS))
    }

    fn build_pool(self) -> Result<ThreadPool> {
        pool(self.count(BUILD_THREADS))
    }
}

fn pool(threads: usize) -> Result<ThreadPool> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|error| Failure::failed(format!("cannot start threads: {error}")))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Work {
    pub files: usize,
    pub changed: usize,
    pub rechecked: usize,
    pub has_new_options: bool,
    pub has_slow_check: bool,
}

impl Work {
    pub fn needs_rebuild(&self, age: Duration) -> bool {
        let limit = MIN_CHANGED.max(self.files / CHANGED_SHARE);
        self.changed > limit
            || self.has_new_options
            || age >= SETTLED && (self.has_slow_check || self.rechecked > limit)
    }
}

#[derive(Debug)]
pub struct Answer<T> {
    pub value: T,
    pub stale_after: Option<u64>,
    pub memory_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    Vanished,
    Damaged,
    Foreign,
}

enum Built {
    Done,
    Newer,
    NoAccess(String),
}

#[derive(Debug, Clone)]
pub struct Index {
    home: Home,
    id: ProjectId,
    common_dir: PathBuf,
    pub root: PathBuf,
    dir: PathBuf,
    copy: String,
    threads: Threads,
    wait: Duration,
}

impl Index {
    pub fn new(
        home: &Home,
        id: &ProjectId,
        project: &Project,
        root: PathBuf,
        threads: Threads,
    ) -> Result<Self> {
        Ok(Self {
            dir: home.project(id)?,
            home: home.clone(),
            id: id.clone(),
            common_dir: project.common_dir.clone(),
            copy: copy_key(&root),
            root,
            threads,
            wait: WAIT,
        })
    }

    #[cfg(test)]
    pub const fn wait_at_most(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    fn lock_path(&self) -> PathBuf {
        lock_path(&self.dir)
    }

    pub fn segments(&self) -> Result<Vec<SegmentFile>> {
        let mut files = SegmentFile::list(&self.dir).map_err(Failure::io(&self.dir))?;
        files.retain(|file| {
            file.copy == self.copy && file.kind == FileKind::Segment && file.is_own_version()
        });
        Ok(files)
    }

    pub fn ask<T>(
        &self,
        mut question: impl FnMut(Option<&Segment>) -> code_index_core::Result<(T, Work)>,
    ) -> Result<Answer<T>> {
        let deadline = Instant::now() + self.wait;
        let mut unusable = BTreeSet::new();
        let (mut builds, mut retries) = (0, 0);
        let memory_reason = loop {
            let segments = self.segments()?;
            let newest = segments.first().map_or(0, |file| file.generation);
            let mut has_vanished = false;
            for file in &segments {
                if unusable.contains(&file.generation) {
                    continue;
                }
                match attempt(&file.path, &mut question)? {
                    Ok((value, work)) => {
                        let is_stale = file.generation < newest || work.needs_rebuild(age(file));
                        return Ok(Answer {
                            value,
                            stale_after: is_stale.then_some(newest),
                            memory_reason: None,
                        });
                    }
                    Err(Trouble::Vanished) => has_vanished = true,
                    Err(Trouble::Damaged | Trouble::Foreign) => {
                        unusable.insert(file.generation);
                    }
                }
            }
            if has_vanished && retries < MAX_RETRIES {
                retries += 1;
                continue;
            }
            if builds == MAX_BUILDS {
                break "new index files cannot be read back".to_owned();
            }
            match Lock::try_take(&self.lock_path()) {
                Ok(Some(lock)) => match self.build(&lock, |generation| {
                    generation.is_some_and(|generation| !unusable.contains(&generation))
                })? {
                    Built::Done => builds += 1,
                    Built::Newer => {}
                    Built::NoAccess(reason) => break reason,
                },
                Ok(None) if pause(deadline) => {}
                Ok(None) => return Err(busy(self.wait)),
                Err(error) => break error.to_string(),
            }
        };
        let (value, _) = question(None)?;
        Ok(Answer {
            value,
            stale_after: None,
            memory_reason: Some(format!("{}: {memory_reason}", self.dir.display())),
        })
    }

    pub fn refresh_locked(&self, lock: &Lock) -> Result<()> {
        match self.build(lock, |_| false)? {
            Built::Done | Built::Newer => Ok(()),
            Built::NoAccess(reason) => Err(Failure::failed(format!(
                "cannot write to {}: {reason}; check permissions and free space",
                self.dir.display()
            ))),
        }
    }

    pub fn rebuild_after(&self, known: u64) -> Result<()> {
        let lock = Lock::take(&self.lock_path(), self.wait)?;
        self.build(&lock, |generation| {
            generation.is_some_and(|generation| generation > known)
        })?;
        Ok(())
    }

    pub fn rebuild_in_background(&self, known: u64) {
        let probe = Lock::try_take(&self.lock_path());
        if matches!(probe, Ok(Some(_))) {
            drop(probe);
            drop(self.start_rebuild(known));
        }
    }

    fn start_rebuild(&self, known: u64) -> std::io::Result<()> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg(REBUILD_COMMAND)
            .arg(self.id.as_str())
            .arg(&self.root)
            .arg(known.to_string())
            .env(HOME_VARIABLE, self.home.dir())
            .current_dir(self.home.dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(threads) = self.threads.0 {
            command.arg("--threads").arg(threads.to_string());
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command.spawn().map(drop)
    }

    fn registered(&self) -> Result<Project> {
        Registry::load(&self.home)?
            .projects
            .remove(&self.id)
            .filter(|project| project.common_dir == self.common_dir)
            .ok_or_else(|| Failure {
                code: NOT_INDEXED,
                message: format!("project {} was removed or moved meanwhile; use rg", self.id),
            })
    }

    fn build(&self, _lock: &Lock, is_enough: impl Fn(Option<u64>) -> bool) -> Result<Built> {
        let project = self.registered()?;
        let segments = self.segments()?;
        let newest = segments.first().map(|file| file.generation);
        if is_enough(newest) {
            return Ok(Built::Newer);
        }
        let source = Source::open(&self.root, &options(&project))?;
        let pool = self.threads.build_pool()?;
        let next = newest.unwrap_or(0) + 1;
        let file = |kind| SegmentFile::new(&self.dir, &self.copy, next, kind).path;
        let (temporary, target) = (file(FileKind::Temporary), file(FileKind::Segment));
        self.clean(|file| file.kind == FileKind::Temporary);

        let built = pool.install(|| code_index_core::build(&source, &temporary));
        let result = match built {
            Ok(_) => self.registered().map(|_| {
                let renamed =
                    std::fs::rename(&temporary, &target).and_then(|()| sync_dir(&self.dir));
                renamed.map_or_else(|error| Built::NoAccess(error.to_string()), |()| Built::Done)
            }),
            Err(Error::Io { path, source }) if path == temporary => {
                Ok(Built::NoAccess(source.to_string()))
            }
            Err(error) => Err(error.into()),
        };
        if matches!(result, Ok(Built::Done)) {
            self.clean(|file| {
                file.generation < next
                    && !matches!(Segment::open(&file.path), Err(Error::Version { .. }))
            });
        } else {
            drop(remove_if_present(&temporary));
        }
        result
    }

    fn clean(&self, is_old: impl Fn(&SegmentFile) -> bool) {
        for file in SegmentFile::list(&self.dir).unwrap_or_default() {
            if file.copy == self.copy && file.is_own_version() && is_old(&file) {
                drop(remove_if_present(&file.path));
            }
        }
    }
}

pub fn lock_path(dir: &Path) -> PathBuf {
    dir.join("lock")
}

pub fn options(project: &Project) -> Options {
    Options {
        include: with_children(&project.include),
        exclude: project.exclude.clone(),
    }
}

pub fn with_children(globs: &[String]) -> Vec<String> {
    globs
        .iter()
        .flat_map(|glob| [glob.clone(), format!("{}/**", glob.trim_end_matches('/'))])
        .collect()
}

fn attempt<T>(
    path: &Path,
    question: &mut impl FnMut(Option<&Segment>) -> code_index_core::Result<T>,
) -> Result<std::result::Result<T, Trouble>> {
    let answer = Segment::open(path).and_then(|segment| question(Some(&segment)));
    Ok(match answer {
        Ok(value) => Ok(value),
        Err(Error::Io { path: at, source }) if at == path => {
            Err(if source.kind() == ErrorKind::NotFound {
                Trouble::Vanished
            } else {
                Trouble::Damaged
            })
        }
        Err(Error::Corrupt(_)) => Err(Trouble::Damaged),
        Err(Error::Version { .. }) => Err(Trouble::Foreign),
        Err(error) => return Err(error.into()),
    })
}

fn age(file: &SegmentFile) -> Duration {
    file.path
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.elapsed().ok())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyState {
    Present,
    Missing,
    Foreign,
}

pub fn state(root: &Path, common_dir: &Path) -> CopyState {
    match WorkingCopy::containing(root) {
        Ok(copy) if copy.common_dir == common_dir && copy.root == root => CopyState::Present,
        Ok(_) => CopyState::Foreign,
        Err(_) if root.is_dir() => CopyState::Foreign,
        Err(_) => CopyState::Missing,
    }
}

pub fn copies(project: &Project) -> std::io::Result<Vec<PathBuf>> {
    project.common_dir.metadata()?;
    let mut roots = vec![project.root.clone()];
    roots.extend(linked_copies(&project.common_dir)?);
    Ok(roots)
}
