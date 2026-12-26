#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(windows)]
mod system;
mod tcp;

#[cfg(windows)]
pub use system::{console, job, launch, pipe, process, socket};
pub use tcp::{TcpRow, client_process};
