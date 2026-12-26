use std::io;

use windows::Win32::System::Console::{
    AttachConsole, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler,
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
