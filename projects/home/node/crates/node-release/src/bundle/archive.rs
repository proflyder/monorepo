use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail, ensure};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};

const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PADDING: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;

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
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            _ => bail!("{} leaves the archive", path.display()),
        }
    }
    ensure!(!clean.as_os_str().is_empty(), "an entry has no name");
    Ok(clean)
}

pub enum Kind {
    Directory,
    File { executable: bool },
}

pub fn visit(
    source: impl Read,
    mut visitor: impl FnMut(&Path, Kind, u64, &mut dyn Read) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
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

pub fn unpack(source: impl Read, destination: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    visit(source, |path, kind, _, contents| {
        let target = destination.join(path);
        match kind {
            Kind::Directory => std::fs::create_dir_all(&target)?,
            Kind::File { executable } => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(if executable { 0o755 } else { 0o644 })
                    .open(&target)
                    .with_context(|| format!("cannot create {}", path.display()))?;
                io::copy(contents, &mut file)?;
                file.flush()?;
            }
        }
        Ok(())
    })
}
