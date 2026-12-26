#[cfg(unix)]
mod mac;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use mac::*;
#[cfg(windows)]
pub use windows::*;
