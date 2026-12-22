#![forbid(unsafe_code)]

pub mod delta;
mod error;
pub mod lines;
pub mod rank;
pub mod segment;
pub mod source;
pub mod text;

#[cfg(test)]
mod tests;

pub use delta::Delta;
pub use error::{Error, Result};
pub use lines::{Lines, Place};
pub use rank::{FileHit, Hit, Postings, Ranked, top, top_files};
pub use segment::{BuildStats, Segment, build};
pub use source::{Changes, Fingerprint, Options, Source, WorkingCopy, linked_copies};
pub use text::Query;
