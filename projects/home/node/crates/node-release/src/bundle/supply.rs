use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, ensure};

use super::archive::{Hashing, Kind, relative, visit};
use super::components::{Component, ContentKind};

const MAX_BYTES: u64 = 1024 * 1024 * 1024;

pub fn add<'a>(
    components: impl IntoIterator<Item = &'a Component>,
    downloads: &Path,
    tree: &Path,
) -> anyhow::Result<()> {
    for component in components {
        let checked = checked_copy(component, downloads, tree)?;
        place(component, checked, tree)
            .with_context(|| format!("cannot unpack {}", component.name))?;
    }
    Ok(())
}

fn checked_copy(component: &Component, downloads: &Path, tree: &Path) -> anyhow::Result<File> {
    let name = &component.name;
    let mut source = File::open(downloads.join(relative(name.as_ref())?))
        .with_context(|| {
            format!(
                "save {} as \"{name}\" in the directory of --downloads",
                component.url
            )
        })?
        .take(MAX_BYTES);
    let path = tree.join(".download");
    let mut copy = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    std::io::copy(&mut source, &mut copy).with_context(|| format!("cannot copy {name}"))?;
    copy.seek(SeekFrom::Start(0))?;
    let digest = Hashing::new(&copy).finish()?;
    ensure!(
        digest == component.sha256,
        "{name}: the download has digest {digest}"
    );
    copy.seek(SeekFrom::Start(0))?;
    Ok(copy)
}

fn place(component: &Component, mut source: File, tree: &Path) -> anyhow::Result<()> {
    let mut added = 0_usize;
    match &component.content {
        ContentKind::File { into } => {
            write(tree, into.as_ref(), true, &mut source)?;
            added += 1;
        }
        ContentKind::Member { member, into } => visit(source, |path, kind, _, contents| {
            if path == Path::new(member) && matches!(kind, Kind::File { .. }) {
                write(tree, into.as_ref(), true, contents)?;
                added += 1;
            }
            Ok(())
        })?,
        ContentKind::Tree { strip, into } => visit(source, |path, kind, _, contents| {
            let inner = path
                .strip_prefix(strip)
                .with_context(|| format!("{} is outside {strip}", path.display()))?;
            if let Kind::File { executable } = kind {
                write(tree, &Path::new(into).join(inner), executable, contents)?;
                added += 1;
            }
            Ok(())
        })?,
    }
    ensure!(added > 0, "nothing was found in it");
    Ok(())
}

fn write(tree: &Path, into: &Path, executable: bool, from: &mut dyn Read) -> anyhow::Result<()> {
    let target = tree.join(relative(into)?);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o755 } else { 0o644 })
        .open(&target)
        .with_context(|| format!("cannot create {}", into.display()))?;
    std::io::copy(from, &mut file)?;
    Ok(())
}
