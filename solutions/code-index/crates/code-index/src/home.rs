use std::ffi::OsString;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use xxhash_rust::xxh3::xxh3_64;

use crate::failure::{Failure, Result};
use crate::registry::ProjectId;

pub const HOME_VARIABLE: &str = "CODE_INDEX_HOME";
const POLL: Duration = Duration::from_millis(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
    dir: PathBuf,
}

#[derive(Debug)]
pub struct Lock {
    _file: File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Segment,
    Temporary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentFile {
    pub path: PathBuf,
    pub copy: String,
    pub format: u32,
    pub text: u32,
    pub generation: u64,
    pub kind: FileKind,
}

impl Home {
    pub fn find() -> Result<Self> {
        let set = |name| {
            std::env::var_os(name)
                .filter(|value: &OsString| !value.is_empty())
                .map(PathBuf::from)
        };
        let dir = if let Some(dir) = set(HOME_VARIABLE) {
            std::path::absolute(&dir).map_err(Failure::io(&dir))?
        } else if let Some(data) = set("XDG_DATA_HOME").filter(|dir| dir.is_absolute()) {
            data.join("code-index")
        } else {
            std::env::home_dir()
                .filter(|dir| dir.is_absolute())
                .map(|home| home.join(".local/share/code-index"))
                .ok_or_else(|| {
                    Failure::failed(format!(
                        "no home directory; set {HOME_VARIABLE} to an absolute path"
                    ))
                })?
        };
        Self::at(dir)
    }

    pub fn at(dir: PathBuf) -> Result<Self> {
        refuse_link(&dir)?;
        refuse_link(&dir.join("projects"))?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn registry(&self) -> PathBuf {
        self.dir.join("registry.json")
    }

    pub fn registry_lock(&self) -> PathBuf {
        self.dir.join("registry.lock")
    }

    pub fn projects(&self) -> PathBuf {
        self.dir.join("projects")
    }

    pub fn project(&self, id: &ProjectId) -> Result<PathBuf> {
        let dir = self.projects().join(id.as_str());
        refuse_link(&dir)?;
        Ok(dir)
    }
}

fn refuse_link(dir: &Path) -> Result<()> {
    match dir.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Failure::io(dir)(error)),
        Ok(_) => Err(Failure::failed(format!(
            "{} is a link or a file, not a directory; set {HOME_VARIABLE} to the real directory or move it away",
            dir.display()
        ))),
    }
}

pub fn create_dir(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent().filter(|parent| !parent.is_dir()) {
        create_dir(parent)?;
    }
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

impl Lock {
    pub fn try_take(path: &Path) -> std::io::Result<Option<Self>> {
        if let Some(dir) = path.parent() {
            create_dir(dir)?;
        }
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    pub fn take(path: &Path, wait: Duration) -> Result<Self> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(lock) = Self::try_take(path).map_err(Failure::io(path))? {
                return Ok(lock);
            }
            if !pause(deadline) {
                return Err(busy(wait));
            }
        }
    }
}

pub fn busy(wait: Duration) -> Failure {
    Failure::failed(format!(
        "another code-index process has been working on this project for {} s; try again later or use rg",
        wait.as_secs()
    ))
}

pub fn pause(deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    std::thread::sleep(POLL);
    true
}

pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

pub fn replace_file(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    remove_if_present(&temporary)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(text)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    path.parent().map_or(Ok(()), sync_dir)
}

pub fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn copy_key(root: &Path) -> String {
    format!("{:016x}", xxh3_64(root.as_os_str().as_encoded_bytes()))
}

impl SegmentFile {
    pub fn new(dir: &Path, copy: &str, generation: u64, kind: FileKind) -> Self {
        let (format, text) = (
            code_index_core::segment::FORMAT_VERSION,
            code_index_core::text::VERSION,
        );
        let end = match kind {
            FileKind::Segment => "seg",
            FileKind::Temporary => "tmp",
        };
        Self {
            path: dir.join(format!("{copy}-f{format}-t{text}-g{generation}.{end}")),
            copy: copy.to_owned(),
            format,
            text,
            generation,
            kind,
        }
    }

    pub fn is_own_version(&self) -> bool {
        self.format == code_index_core::segment::FORMAT_VERSION
            && self.text == code_index_core::text::VERSION
    }

    fn parse(path: PathBuf) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let (stem, kind) = if let Some(stem) = name.strip_suffix(".seg") {
            (stem, FileKind::Segment)
        } else {
            (name.strip_suffix(".tmp")?, FileKind::Temporary)
        };
        let mut parts = stem.split('-');
        let copy = parts.next()?.to_owned();
        let is_key =
            copy.len() == 16 && copy.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let mut number = |mark: char| {
            let digits = parts.next()?.strip_prefix(mark)?;
            let is_plain = (1..=15).contains(&digits.len())
                && digits.bytes().all(|byte| byte.is_ascii_digit());
            digits.parse::<u64>().ok().filter(|_| is_plain)
        };
        let format = u32::try_from(number('f')?).ok()?;
        let text = u32::try_from(number('t')?).ok()?;
        let generation = number('g')?;
        (is_key && parts.next().is_none()).then_some(Self {
            path,
            copy,
            format,
            text,
            generation,
            kind,
        })
    }

    pub fn list(dir: &Path) -> std::io::Result<Vec<Self>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut files = Vec::new();
        for entry in entries {
            files.extend(Self::parse(entry?.path()));
        }
        files.sort_unstable_by(|a, b| {
            (&a.copy, b.generation, &a.path).cmp(&(&b.copy, a.generation, &b.path))
        });
        Ok(files)
    }

    pub fn bytes(&self) -> u64 {
        self.path.symlink_metadata().map_or(0, |meta| meta.len())
    }
}
