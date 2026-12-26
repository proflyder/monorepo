use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use clap::Args;
use flate2::Compression;
use flate2::write::GzEncoder;
use tar::{Builder, EntryType, Header};

use super::components::{self, Component, Platform};
use super::{Manifest, Product};
use crate::version::Version;

#[derive(Args)]
pub struct Order {
    #[arg(long)]
    version: Version,
    #[arg(long)]
    components: PathBuf,
    #[arg(long, value_enum)]
    platform: Platform,
    #[arg(long)]
    programs: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

impl Order {
    #[must_use]
    pub const fn platform(&self) -> Platform {
        self.platform
    }

    pub fn fill(&self, product: &Product) -> anyhow::Result<PathBuf> {
        pack(
            &Inputs {
                product,
                version: self.version,
                components: &components::load(&self.components, self.platform)?,
                programs: &self.programs,
            },
            &self.output,
        )
    }
}

pub struct Inputs<'a> {
    pub product: &'a Product,
    pub version: Version,
    pub components: &'a [Component],
    pub programs: &'a Path,
}

pub fn pack(inputs: &Inputs<'_>, output: &Path) -> anyhow::Result<PathBuf> {
    let missing: Vec<_> = inputs
        .product
        .programs
        .iter()
        .copied()
        .filter(|program| !inputs.programs.join(program).is_file())
        .collect();
    ensure!(
        missing.is_empty(),
        "programs are missing: {}",
        missing.join(", ")
    );
    let target = output.join(inputs.product.file_name(inputs.version));
    let staged = output.join(".bundle.new");
    let mut writer = Writer::create(&staged)?;
    writer.manifest(inputs)?;
    for program in inputs.product.programs {
        let path = inputs.programs.join(program);
        writer.file(&format!("bin/{program}"), true, &path)?;
    }
    writer.finish()?;
    std::fs::rename(&staged, &target)?;
    Ok(target)
}

fn open(path: &Path) -> anyhow::Result<BufReader<File>> {
    File::open(path)
        .map(BufReader::new)
        .with_context(|| format!("cannot open {}", path.display()))
}

struct Writer(Builder<GzEncoder<BufWriter<File>>>);

impl Writer {
    fn create(path: &Path) -> anyhow::Result<Self> {
        let file =
            File::create(path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self(Builder::new(GzEncoder::new(
            BufWriter::new(file),
            Compression::fast(),
        ))))
    }

    fn entry(
        &mut self,
        path: &Path,
        executable: bool,
        size: u64,
        contents: impl Read,
    ) -> anyhow::Result<()> {
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_mode(if executable { 0o755 } else { 0o644 });
        header.set_size(size);
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        self.0
            .append_data(&mut header, path, contents)
            .with_context(|| format!("cannot add {}", path.display()))
    }

    fn manifest(&mut self, inputs: &Inputs<'_>) -> anyhow::Result<()> {
        let manifest = Manifest {
            version: inputs.version,
            components: inputs.components.to_vec(),
        };
        let text = serde_json::to_vec_pretty(&manifest)?;
        self.entry(
            Path::new("manifest.json"),
            false,
            text.len() as u64,
            text.as_slice(),
        )
    }

    fn file(&mut self, name: &str, executable: bool, source: &Path) -> anyhow::Result<()> {
        let size = source.metadata()?.len();
        self.entry(Path::new(name), executable, size, open(source)?)
    }

    fn finish(self) -> anyhow::Result<()> {
        let mut file = self.0.into_inner()?.finish()?;
        file.flush()?;
        Ok(file.get_ref().sync_all()?)
    }
}
