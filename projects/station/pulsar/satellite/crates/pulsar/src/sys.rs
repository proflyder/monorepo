use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{FromRawFd, RawFd};

pub fn memfd(name: &CStr) -> io::Result<File> {
    // SAFETY: name is a live NUL-terminated string and MFD_CLOEXEC is a valid memfd_create flag.
    let fd = unsafe { libc::syscall(libc::SYS_memfd_create, name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    #[allow(
        clippy::unnecessary_cast,
        clippy::cast_possible_truncation,
        reason = "syscall returns c_long, a successful memfd_create returns an int descriptor"
    )]
    let fd = fd as RawFd;
    // SAFETY: memfd_create returned a fresh open descriptor that nothing else owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub fn write_stderr(msg: &[u8]) {
    // SAFETY: the pointer and length describe a live byte slice.
    let _ = unsafe { libc::write(2, msg.as_ptr().cast(), msg.len()) };
}

pub fn exit_now(status: i32) -> ! {
    // SAFETY: _exit has no preconditions.
    unsafe { libc::_exit(status) }
}
