#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    hub_connector_windows::system::tray()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("this program runs on Windows only");
    ExitCode::FAILURE
}
