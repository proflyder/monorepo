use std::fs::File;
use std::io::{self, Seek as _, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use hub_identity::file::{FileError, open_append, read_private, remove, sync_parent};
use hub_policy::{AuditEvent, AuditSink, AuditUnavailable};
use hub_protocol::channel::AuditAction;

use super::chain::{ChainError, Head, append, follow, read};
use super::{AuditTrail, StoredEvent};
use crate::lock;

const SEGMENT_BYTES: u64 = 4 * 1024 * 1024;
const LONGEST_LINE_BYTES: u64 = 64 * 1024;
const MAX_SEGMENTS: usize = 32;
const PREFIX: &str = "audit-";
const SUFFIX: &str = ".jsonl";

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("cannot list the audit log: {0}")]
    List(io::Error),
    #[error("{} line {line}: {source}", path.display())]
    Broken {
        path: PathBuf,
        line: usize,
        source: ChainError,
    },
}

pub(super) trait LogFile: Write + Send {
    fn size(&self) -> io::Result<u64>;

    fn cut(&self, length: u64) -> io::Result<()>;

    fn sync(&self) -> io::Result<()>;
}

impl LogFile for File {
    fn size(&self) -> io::Result<u64> {
        self.metadata().map(|metadata| metadata.len())
    }

    fn cut(&self, length: u64) -> io::Result<()> {
        self.set_len(length)?;
        let mut file = self;
        file.seek(SeekFrom::End(0)).map(|_| ())
    }

    fn sync(&self) -> io::Result<()> {
        self.sync_data()
    }
}

struct Writer {
    file: Box<dyn LogFile>,
    length: u64,
    head: Head,
    segments: Vec<u64>,
    torn: bool,
}

pub struct FileAudit {
    directory: PathBuf,
    segment_bytes: u64,
    writer: Mutex<Writer>,
    writable: AtomicBool,
}

impl FileAudit {
    pub fn open(directory: &Path) -> Result<Self, LogError> {
        Self::open_with(directory, SEGMENT_BYTES)
    }

    pub(super) fn open_with(directory: &Path, segment_bytes: u64) -> Result<Self, LogError> {
        let mut segments = list_segments(directory)?;
        if let Some(&last) = segments.last() {
            drop_torn_line(&segment_path(directory, last))?;
        }
        let head = verify_segments(directory, &segments)?.unwrap_or(Head::START);
        let first = segments.last().copied().unwrap_or(1);
        if segments.is_empty() {
            segments.push(first);
        }
        let file = open_append(&segment_path(directory, first))?;
        sync_parent(&segment_path(directory, first))?;
        let length = file.size().map_err(LogError::List)?;
        Ok(Self {
            directory: directory.to_owned(),
            segment_bytes,
            writer: Mutex::new(Writer {
                file: Box::new(file),
                length,
                head,
                segments,
                torn: false,
            }),
            writable: AtomicBool::new(true),
        })
    }

    #[must_use]
    pub fn head(&self) -> Head {
        lock(&self.writer).head
    }

    fn write(&self, event: AuditEvent) -> Result<(), LogError> {
        let durable = needs_sync(event.action);
        let mut writer = lock(&self.writer);
        let (line, head) = append(writer.head, event.into());
        if writer.length >= self.segment_bytes {
            self.start_segment(&mut writer, head.sequence)?;
        }
        writer.append(&line, durable).map_err(LogError::List)?;
        writer.head = head;
        drop(writer);
        Ok(())
    }

    fn start_segment(&self, writer: &mut Writer, first: u64) -> Result<(), LogError> {
        writer.file.sync().map_err(LogError::List)?;
        let path = segment_path(&self.directory, first);
        let file = open_append(&path)?;
        sync_parent(&path)?;
        writer.length = file.size().map_err(LogError::List)?;
        writer.file = Box::new(file);
        if writer.segments.last() != Some(&first) {
            writer.segments.push(first);
        }
        while writer.segments.len() > MAX_SEGMENTS {
            remove(&segment_path(&self.directory, writer.segments[0]))?;
            writer.segments.remove(0);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn with_file(directory: &Path, file: Box<dyn LogFile>) -> Self {
        Self {
            directory: directory.to_owned(),
            segment_bytes: SEGMENT_BYTES,
            writer: Mutex::new(Writer {
                file,
                length: 0,
                head: Head::START,
                segments: vec![1],
                torn: false,
            }),
            writable: AtomicBool::new(true),
        }
    }
}

impl Writer {
    fn is_untouched(&self) -> bool {
        self.file.size().is_ok_and(|size| size == self.length)
    }

    fn append(&mut self, line: &str, durable: bool) -> io::Result<()> {
        if self.torn {
            self.file.cut(self.length)?;
            self.torn = false;
        }
        if !self.is_untouched() {
            return Err(io::Error::other("another program changed the log"));
        }
        let result = self
            .file
            .write_all(line.as_bytes())
            .and_then(|()| if durable { self.file.sync() } else { Ok(()) });
        match result {
            Ok(()) => {
                self.length += u64::try_from(line.len()).unwrap_or(u64::MAX);
                Ok(())
            }
            Err(error) => {
                self.torn = self.file.cut(self.length).is_err();
                Err(error)
            }
        }
    }
}

const fn needs_sync(action: AuditAction) -> bool {
    !matches!(
        action,
        AuditAction::AUDIT_ACTION_OPEN_APP | AuditAction::AUDIT_ACTION_TASK
    )
}

impl AuditSink for FileAudit {
    fn record(&self, event: AuditEvent) -> Result<(), AuditUnavailable> {
        let result = self.write(event);
        self.writable.store(result.is_ok(), Ordering::Relaxed);
        result.map_err(|error| {
            tracing::error!(%error, "the audit log cannot be written");
            AuditUnavailable
        })
    }
}

impl AuditTrail for FileAudit {
    fn page(
        &self,
        before: Option<u64>,
        size: usize,
    ) -> Result<Vec<(u64, StoredEvent)>, AuditUnavailable> {
        let (segments, last) = {
            let writer = lock(&self.writer);
            (writer.segments.clone(), writer.head.sequence)
        };
        let end = before.map_or(last, |before| before.saturating_sub(1).min(last));
        let mut entries = Vec::with_capacity(size);
        for first in segments.into_iter().rev().filter(|first| *first <= end) {
            let path = segment_path(&self.directory, first);
            let content = read_private(&path, self.segment_bytes + LONGEST_LINE_BYTES)
                .map_err(|_| AuditUnavailable)?;
            let text = std::str::from_utf8(&content).map_err(|_| AuditUnavailable)?;
            let wanted = usize::try_from(end - first + 1).unwrap_or(usize::MAX);
            let lines: Vec<&str> = text.lines().take(wanted).collect();
            for line in lines.iter().rev().take(size - entries.len()) {
                let (head, event, _) = read(line).map_err(|_| AuditUnavailable)?;
                entries.push((head.sequence, event));
            }
            if entries.len() == size {
                break;
            }
        }
        Ok(entries)
    }

    fn is_writable(&self) -> bool {
        self.writable.load(Ordering::Relaxed) && lock(&self.writer).is_untouched()
    }
}

pub fn verify_directory(directory: &Path) -> Result<Option<Head>, LogError> {
    verify_segments(directory, &list_segments(directory)?)
}

fn verify_segments(directory: &Path, segments: &[u64]) -> Result<Option<Head>, LogError> {
    let mut head = None;
    for &first in segments {
        let path = segment_path(directory, first);
        let broken = |line, source| LogError::Broken {
            path: path.clone(),
            line,
            source,
        };
        let content = read_private(&path, 2 * SEGMENT_BYTES)?;
        let text = std::str::from_utf8(&content).map_err(|_| broken(0, ChainError::Form))?;
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(broken(text.lines().count(), ChainError::Form));
        }
        for (index, line) in text.lines().enumerate() {
            let next = follow(head, line).map_err(|error| broken(index + 1, error))?;
            if index == 0 && next.sequence != first {
                return Err(broken(1, ChainError::Order));
            }
            head = Some(next);
        }
    }
    Ok(head)
}

fn drop_torn_line(path: &Path) -> Result<(), LogError> {
    let content = read_private(path, 2 * SEGMENT_BYTES)?;
    let complete = content
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |end| end + 1);
    if complete == content.len() {
        return Ok(());
    }
    tracing::warn!(
        bytes = content.len() - complete,
        "removing an audit line that was never confirmed"
    );
    let file = open_append(path)?;
    file.cut(u64::try_from(complete).unwrap_or_default())
        .and_then(|()| file.sync())
        .map_err(LogError::List)
}

fn segment_path(directory: &Path, first: u64) -> PathBuf {
    directory.join(format!("{PREFIX}{first:020}{SUFFIX}"))
}

fn list_segments(directory: &Path) -> Result<Vec<u64>, LogError> {
    let mut segments = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(LogError::List)? {
        let name = entry.map_err(LogError::List)?.file_name();
        let first = name
            .to_str()
            .and_then(|name| name.strip_prefix(PREFIX))
            .and_then(|name| name.strip_suffix(SUFFIX))
            .and_then(|number| number.parse::<u64>().ok());
        segments.extend(first);
    }
    segments.sort_unstable();
    Ok(segments)
}

#[cfg(test)]
mod tests;
