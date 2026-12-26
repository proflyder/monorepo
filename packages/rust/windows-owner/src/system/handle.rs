use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle as _, OwnedHandle};

use windows::Win32::Foundation::HANDLE;

use super::error::failure;

pub fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

pub unsafe fn owned(result: windows::core::Result<HANDLE>) -> io::Result<OwnedHandle> {
    let handle = result.map_err(|error| failure(&error))?;
    // SAFETY: the caller passes the result of a call that hands over a new handle, which nothing else closes.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

pub fn opened(
    open: impl FnOnce(*mut HANDLE) -> windows::core::Result<()>,
) -> io::Result<OwnedHandle> {
    let mut handle = HANDLE::default();
    let result = open(&raw mut handle).map(|()| handle);
    // SAFETY: every caller passes a function that stores a new handle when it succeeds.
    unsafe { owned(result) }
}
