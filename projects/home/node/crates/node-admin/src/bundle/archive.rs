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

#[cfg(test)]
pub(crate) mod tests {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use tar::{Builder, Header};

    use super::*;

    pub fn archive(entries: &[(&str, EntryType, &[u8])]) -> Vec<u8> {
        let mut builder = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (name, kind, contents) in entries {
            let mut header = Header::new_gnu();
            header.as_gnu_mut().expect("gnu").name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_mode(0o4755);
            header.set_size(contents.len() as u64);
            if kind.is_symlink() || kind.is_hard_link() {
                header.set_link_name("/etc/passwd").expect("link");
            }
            header.set_cksum();
            builder.append(&header, *contents).expect("append");
        }
        builder
            .into_inner()
            .expect("finish")
            .finish()
            .expect("compress")
    }

    #[test]
    fn files_and_directories_are_unpacked_without_special_bits() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("directory");
        let bytes = archive(&[
            ("./", EntryType::Directory, b""),
            ("bin", EntryType::Directory, b""),
            ("bin/tool", EntryType::Regular, b"tool"),
            ("deep/er/file", EntryType::Regular, b"file"),
        ]);
        unpack(bytes.as_slice(), directory.path()).expect("unpack");
        let tool = directory.path().join("bin/tool");
        assert_eq!(std::fs::read(&tool).expect("read"), b"tool");
        let mode = tool.metadata().expect("metadata").permissions().mode();
        assert_eq!(mode & 0o7022, 0);
        assert!(directory.path().join("deep/er/file").exists());
    }

    #[test]
    fn dangerous_entries_are_refused() {
        for entry in [
            ("../escape", EntryType::Regular, &b"x"[..]),
            ("/absolute", EntryType::Regular, b"x"),
            ("a/../../b", EntryType::Regular, b"x"),
            ("link", EntryType::Symlink, b""),
            ("hard", EntryType::Link, b""),
            ("pipe", EntryType::Fifo, b""),
            ("device", EntryType::Char, b""),
        ] {
            let parent = tempfile::tempdir().expect("directory");
            let inside = parent.path().join("inside");
            std::fs::create_dir(&inside).expect("create");
            assert!(
                unpack(archive(&[entry]).as_slice(), &inside).is_err(),
                "{}",
                entry.0
            );
            assert_eq!(std::fs::read_dir(&inside).expect("list").count(), 0);
            assert_eq!(std::fs::read_dir(parent.path()).expect("list").count(), 1);
        }
    }

    #[test]
    fn a_file_is_never_written_twice() {
        let directory = tempfile::tempdir().expect("directory");
        let bytes = archive(&[
            ("file", EntryType::Regular, b"one"),
            ("file", EntryType::Regular, b"two"),
        ]);
        assert!(unpack(bytes.as_slice(), directory.path()).is_err());
    }

    #[test]
    fn damaged_archives_are_errors() {
        let good = archive(&[("file", EntryType::Regular, &[7; 4096])]);
        for length in (0..good.len()).step_by(7) {
            let directory = tempfile::tempdir().expect("directory");
            assert!(
                unpack(&good[..length], directory.path()).is_err(),
                "{length}"
            );
        }
    }

    #[test]
    fn the_digest_covers_bytes_after_the_archive() {
        let mut reader = Hashing::new(&b"abc"[..]);
        let mut first = [0];
        reader.read_exact(&mut first).expect("read");
        assert_eq!(
            reader.finish().expect("digest"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
