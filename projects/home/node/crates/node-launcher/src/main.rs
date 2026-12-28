#![cfg_attr(target_os = "macos", no_std, no_main)]

#[cfg(target_os = "macos")]
mod mac;

#[cfg(not(target_os = "macos"))]
fn main() {}
