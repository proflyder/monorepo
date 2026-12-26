use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle as _;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    AttachConsole, CONSOLE_MODE, CTRL_C_EVENT, ENABLE_ECHO_INPUT, FreeConsole,
    GenerateConsoleCtrlEvent, GetConsoleMode, SetConsoleCtrlHandler, SetConsoleMode,
};

use super::error::failure;

pub fn let_children_be_interrupted() -> io::Result<()> {
    // SAFETY: no handler is passed; the call only clears the flag of this process that children inherit.
    unsafe { SetConsoleCtrlHandler(None, false) }.map_err(|error| failure(&error))
}

pub fn leave_own_and_interrupt(process: u32) -> io::Result<()> {
    // SAFETY: the calls take no pointers and change only the console of this process.
    unsafe {
        let _ = FreeConsole();
        AttachConsole(process)
            .and_then(|()| SetConsoleCtrlHandler(None, true))
            .and_then(|()| GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0))
    }
    .map_err(|error| failure(&error))
}

fn input() -> io::Result<(File, CONSOLE_MODE)> {
    let input = File::options().read(true).write(true).open("CONIN$")?;
    let mut mode = CONSOLE_MODE::default();
    // SAFETY: the handle is open and the pointer is to a live local.
    unsafe { GetConsoleMode(HANDLE(input.as_raw_handle()), &raw mut mode) }
        .map_err(|error| failure(&error))?;
    Ok((input, mode))
}

fn set_mode(input: &File, mode: CONSOLE_MODE) -> io::Result<()> {
    // SAFETY: the handle is open for the whole call.
    unsafe { SetConsoleMode(HANDLE(input.as_raw_handle()), mode) }.map_err(|error| failure(&error))
}

pub fn shows_input() -> io::Result<bool> {
    Ok(input()?.1.contains(ENABLE_ECHO_INPUT))
}

#[derive(Debug)]
pub struct HiddenInput {
    input: File,
    before: CONSOLE_MODE,
}

impl HiddenInput {
    pub fn begin() -> io::Result<Self> {
        let (input, before) = input()?;
        set_mode(&input, before & !ENABLE_ECHO_INPUT)?;
        Ok(Self { input, before })
    }
}

impl Drop for HiddenInput {
    fn drop(&mut self) {
        let _ = set_mode(&self.input, self.before);
    }
}
