use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    hub_connector_windows::system::command()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("this program runs on Windows only");
    ExitCode::FAILURE
}
