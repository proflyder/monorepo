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

#[cfg(test)]
mod tests {
    use super::super::pack::tests::Workshop;
    use super::*;

    fn supply(workshop: &Workshop) -> anyhow::Result<tempfile::TempDir> {
        let tree = tempfile::tempdir()?;
        std::fs::create_dir(tree.path().join("bin"))?;
        std::fs::write(tree.path().join("bin/hub-guard"), "guard")?;
        add(&workshop.components, &workshop.downloads(), tree.path())?;
        Ok(tree)
    }

    #[test]
    fn every_kind_of_download_gets_its_place() {
        let tree = supply(&Workshop::new()).expect("supply");
        for (path, contents) in [
            ("bin/claude", "claude"),
            ("bin/codex", "codex"),
            ("bin/codex-code-mode-host", "helper"),
            ("t3/t3", "server"),
            ("t3/client/index.html", "page"),
        ] {
            let read = std::fs::read_to_string(tree.path().join(path)).expect("read");
            assert_eq!(read, contents);
        }
        assert!(!tree.path().join(".download").exists());
    }

    #[test]
    fn a_changed_or_missing_download_is_refused() {
        let workshop = Workshop::new();
        let path = workshop.downloads().join("claude");
        std::fs::write(&path, "other").expect("write");
        assert!(supply(&workshop).is_err());
        std::fs::remove_file(path).expect("remove");
        let error = supply(&workshop).expect_err("missing");
        assert!(error.to_string().contains("https://example.com/1/claude"));
    }

    #[test]
    fn a_component_cannot_leave_the_tree_or_replace_a_program() {
        for into in ["../tool", "/tmp/tool", "bin/hub-guard"] {
            let mut workshop = Workshop::new();
            workshop.components[1].content = ContentKind::File {
                into: into.to_owned(),
            };
            assert!(supply(&workshop).is_err(), "{into}");
        }
        let mut workshop = Workshop::new();
        workshop.components[1].name = "../downloads/claude".to_owned();
        assert!(supply(&workshop).is_err());
    }

    #[test]
    fn an_archive_without_the_program_is_refused() {
        let mut workshop = Workshop::new();
        workshop.components[2].content = ContentKind::Member {
            member: "missing".to_owned(),
            into: "bin/codex".to_owned(),
        };
        assert!(supply(&workshop).is_err());
    }
}
