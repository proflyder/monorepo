mod codec;
mod corpus;
mod read;
mod write;

use std::path::Path;

use crate::error::Result;
use crate::source::Source;

pub use codec::FORMAT_VERSION;
pub use read::Segment;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildStats {
    pub files: u32,
    pub chunks: u32,
    pub terms: u32,
    pub bytes: u64,
}

pub fn build(source: &Source, output: &Path) -> Result<BuildStats> {
    let listing = source.list()?;
    let parts = corpus::read(source, listing.clock, &listing.files)?;
    write::write(source, listing, &parts, output)
}

#[cfg(test)]
pub(crate) use codec::{HEADER_BYTES, reseal};
