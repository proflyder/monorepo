use std::io;
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
};
use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};

use super::error::failure;
use super::handle::raw;
use super::job::own_job_keeps_children;

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("this terminal does not let a program outlive it")]
    KeptByTerminal,
    #[error(transparent)]
    Failed(#[from] io::Error),
}

pub fn outside_of_the_terminal(command: &mut Command) -> Result<Child, LaunchError> {
    keep_own_streams()?;
    let flags = CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB;
    match command.creation_flags(flags.0).spawn() {
        Err(error) if is_denied(&error) && own_job_keeps_children()? => {
            Err(LaunchError::KeptByTerminal)
        }
        result => Ok(result?),
    }
}

fn is_denied(error: &io::Error) -> bool {
    error.raw_os_error().map(i32::cast_unsigned) == Some(ERROR_ACCESS_DENIED.0)
}

fn keep_own_streams() -> io::Result<()> {
    let streams = [raw(&io::stdin()), raw(&io::stdout()), raw(&io::stderr())];
    for stream in streams.into_iter().filter(|stream| !stream.is_invalid()) {
        // SAFETY: the handle is a standard stream of this process, which stays open.
        unsafe { SetHandleInformation(stream, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) }
            .map_err(|error| failure(&error))?;
    }
    Ok(())
}
