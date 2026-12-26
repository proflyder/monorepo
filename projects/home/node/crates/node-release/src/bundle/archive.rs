use std::ffi::OsStr;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail, ensure};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};
use zip::ZipArchive;

use crate::system::create_unpacked;

const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PADDING: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;
const FILE_TYPE: u32 = 0o170_000;
const REGULAR: u32 = 0o100_000;
const ZIP: &[u8] = b"PK\x03\x04";

pub struct Hashing<R> {
    inner: R,
    digest: Sha256,
}

impl<R: Read> Hashing<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            digest: Sha256::new(),
        }
    }

    pub fn finish(mut self) -> io::Result<String> {
        io::copy(&mut self, &mut io::sink())?;
        Ok(hex::encode(self.digest.finalize()))
    }
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = self.inner.read(buffer)?;
        self.digest.update(&buffer[..length]);
        Ok(length)
    }
}

pub fn relative(path: &Path) -> anyhow::Result<PathBuf> {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) if !names_a_stream(part) => clean.push(part),
            Component::CurDir => {}
            _ => bail!("{} leaves the archive", path.display()),
        }
    }
    ensure!(!clean.as_os_str().is_empty(), "an entry has no name");
    Ok(clean)
}

fn names_a_stream(part: &OsStr) -> bool {
    cfg!(windows) && part.as_encoded_bytes().contains(&b':')
}

pub enum Kind {
    Directory,
    File { executable: bool },
}

type Visitor<'a> = dyn FnMut(&Path, Kind, u64, &mut dyn Read) -> anyhow::Result<()> + 'a;

pub fn visit(
    mut source: impl Read + Seek,
    mut visitor: impl FnMut(&Path, Kind, u64, &mut dyn Read) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let start = source.stream_position()?;
    let mut first = Vec::new();
    source
        .by_ref()
        .take(ZIP.len() as u64)
        .read_to_end(&mut first)?;
    source.seek(SeekFrom::Start(start))?;
    if first == ZIP {
        visit_zip(source, &mut visitor)
    } else {
        visit_tar(source, &mut visitor)
    }
}

fn visit_zip(source: impl Read + Seek, visitor: &mut Visitor<'_>) -> anyhow::Result<()> {
    let mut archive = ZipArchive::new(source)?;
    ensure!(
        archive.len() <= MAX_ENTRIES,
        "the archive has too many entries"
    );
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let size = entry.size();
        total = total.saturating_add(size);
        ensure!(total <= MAX_BYTES, "the archive is too large");
        let name = entry.name()?.into_owned();
        ensure!(!name.contains('\\'), "{name} is not a plain name");
        let kind = if entry.is_dir() {
            Kind::Directory
        } else {
            let mode = entry.unix_mode().unwrap_or(REGULAR);
            ensure!(
                matches!(mode & FILE_TYPE, 0 | REGULAR),
                "{name} is not a file"
            );
            Kind::File {
                executable: mode & 0o111 != 0,
            }
        };
        visitor(
            &relative(Path::new(&name))?,
            kind,
            size,
            &mut entry.by_ref().take(size),
        )?;
        io::copy(&mut entry, &mut io::sink())?;
    }
    Ok(())
}

fn visit_tar(source: impl Read, visitor: &mut Visitor<'_>) -> anyhow::Result<()> {
    let mut archive = Archive::new(GzDecoder::new(source));
    let mut total = 0_u64;
    for (index, entry) in archive.entries()?.enumerate() {
        ensure!(index < MAX_ENTRIES, "the archive has too many entries");
        let mut entry = entry?;
        let size = entry.size();
        total = total.saturating_add(size);
        ensure!(total <= MAX_BYTES, "the archive is too large");
        let raw = entry.path()?.into_owned();
        if raw == Path::new("./") || raw == Path::new(".") {
            continue;
        }
        let path = relative(&raw)?;
        let kind = match entry.header().entry_type() {
            EntryType::Directory => Kind::Directory,
            EntryType::Regular => Kind::File {
                executable: entry.header().mode()? & 0o111 != 0,
            },
            other => bail!("{} is a {other:?}, not a file", path.display()),
        };
        visitor(&path, kind, size, &mut entry)?;
    }
    let mut rest = archive.into_inner().take(MAX_PADDING + 1);
    let padding = io::copy(&mut rest, &mut io::sink())?;
    ensure!(padding <= MAX_PADDING, "the archive has data after its end");
    Ok(())
}

pub fn unpack(source: impl Read + Seek, destination: &Path) -> anyhow::Result<()> {
    visit(source, |path, kind, _, contents| {
        let target = destination.join(path);
        match kind {
            Kind::Directory => std::fs::create_dir_all(&target)?,
            Kind::File { executable } => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = create_unpacked(&target, executable)
                    .with_context(|| format!("cannot create {}", path.display()))?;
                io::copy(contents, &mut file)?;
                file.flush()?;
            }
        }
        Ok(())
    })
}
