#![forbid(unsafe_code)]

pub mod delta;
mod error;
pub mod rank;
pub mod segment;
pub mod source;
pub mod text;

#[cfg(test)]
mod tests;

pub use delta::Delta;
pub use error::{Error, Result};
pub use rank::{Hit, Postings, top};
pub use segment::{BuildStats, Segment, build};
pub use source::{Changes, Fingerprint, Options, Source};
pub use text::Query;
