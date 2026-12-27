use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, anyhow};
use node_release::bundle::archive::Hashing;
use node_release::system::create_private;
use serde::{Deserialize, Serialize};
use tar::{Builder, EntryType, Header};

use crate::catalog::Project;
use crate::keys::PublicKey;
use crate::snapshot::{Entry, Selection, take_all};
use crate::state::{Built, day};

pub const MANIFEST: &str = "manifest.json";
pub const VERSION: u32 = 1;
const LEVEL: i32 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub created: i64,
    pub projects: Vec<Project>,
    pub files: Vec<Entry>,
    pub missing: Vec<String>,
}

pub fn build(
    selection: Selection,
    key: &PublicKey,
    work: &Path,
    target: &Path,
    now: i64,
) -> anyhow::Result<Built> {
    let (taken, gone) = take_all(&selection.files, work)?;
    let threads = selection.threads();
    let manifest = Manifest {
        version: VERSION,
        created: now,
        projects: selection.catalog.projects,
        files: taken.iter().map(|file| file.entry.clone()).collect(),
        missing: [selection.missing, gone].concat(),
    };
    seal(key, target, |archive| {
        let text = serde_json::to_vec(&manifest)?;
        append(archive, MANIFEST, text.len() as u64, now, text.as_slice())?;
        for file in &taken {
            let entry = &file.entry;
            append(
                archive,
                &entry.name,
                entry.size,
                entry.modified,
                file.open()?,
            )?;
        }
        Ok(())
    })?;
    Ok(Built {
        day: day(now),
        bytes: target.metadata()?.len(),
        sha256: digest(target)?,
        threads,
        missing: manifest.missing.len(),
    })
}

pub fn digest(path: &Path) -> anyhow::Result<String> {
    Ok(Hashing::new(File::open(path)?).finish()?)
}

pub(crate) type Archive<'a> = Builder<&'a mut dyn Write>;

pub(crate) fn seal(
    key: &PublicKey,
    target: &Path,
    fill: impl FnOnce(&mut Archive<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let file =
        create_private(target).with_context(|| format!("cannot create {}", target.display()))?;
    let sealed = age::Encryptor::with_recipients(std::iter::once(key.recipient()))
        .map_err(|error| anyhow!("cannot use the public key: {error}"))?
        .wrap_output(BufWriter::new(file))?;
    let mut packed = zstd::stream::write::Encoder::new(sealed, LEVEL)?;
    packed.include_checksum(true)?;
    let mut archive = Builder::new(&mut packed as &mut dyn Write);
    fill(&mut archive)?;
    archive.finish()?;
    drop(archive);
    let file = packed.finish()?.finish()?;
    let file = file
        .into_inner()
        .map_err(std::io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn append(
    archive: &mut Archive<'_>,
    name: &str,
    size: u64,
    modified: i64,
    content: impl Read,
) -> anyhow::Result<()> {
    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(0o600);
    header.set_size(size);
    header.set_mtime(modified.max(0).cast_unsigned());
    archive
        .append_data(&mut header, name, content)
        .with_context(|| format!("cannot pack {name}"))
}
