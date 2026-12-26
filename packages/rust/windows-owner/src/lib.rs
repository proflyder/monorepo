#![deny(clippy::undocumented_unsafe_blocks)]

mod sid;
#[cfg(windows)]
mod system;
mod tcp;

pub use sid::{NotASid, Sid};
#[cfg(windows)]
pub use system::{clock, console, endpoint, file, job, launch, pipe, process, socket};
pub use tcp::{TcpRow, client_process};
