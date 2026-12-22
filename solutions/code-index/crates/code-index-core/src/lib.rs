#![forbid(unsafe_code)]

pub mod delta;
mod error;
mod files;
pub mod lines;
pub mod page;
pub mod rank;
pub mod segment;
pub mod source;
pub mod symbols;
pub mod text;

#[cfg(test)]
mod tests;

pub use delta::Delta;
pub use error::{Error, Result};
pub use lines::{Lines, Place};
pub use page::{Block, Definition, Kind, Language, Page};
pub use rank::{FileHit, Postings, Ranked, top_files};
pub use segment::{BuildStats, Segment, build};
pub use source::{Changes, Fingerprint, Options, Source, WorkingCopy, linked_copies};
pub use symbols::{Mentions, Symbols, closest};
pub use text::{Counter, Query};
