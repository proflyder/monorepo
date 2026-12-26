use std::io;
use std::net::SocketAddr;
use std::os::windows::io::{AsRawHandle, OwnedHandle};

use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, FILETIME, HANDLE, STILL_ACTIVE};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::core::PWSTR;

use super::error::failure;
use super::handle::{opened, owned, raw};
use super::security::sid;
use super::table::tcp_rows;
use crate::sid::Sid;
use crate::tcp::client_process;

const MAX_PATH_UNITS: usize = 32 * 1024;
const ENDED: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub user_sid: Sid,
    pub image_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub started: u64,
    pub image_path: String,
}

pub fn running(id: u32) -> io::Result<Option<Running>> {
    let Some(process) = open_present(id, PROCESS_QUERY_LIMITED_INFORMATION)? else {
        return Ok(None);
    };
    if has_ended(&process)? {
        return Ok(None);
    }
    let started = started(&process)?;
    Ok(image_path(&process).map(|image_path| Running {
        started,
        image_path,
    }))
}

pub fn end(id: u32, since: u64) -> io::Result<()> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
    let Some(process) = open_present(id, rights)? else {
        return Ok(());
    };
    if has_ended(&process)? || started(&process)? != since {
        return Ok(());
    }
    // SAFETY: the handle is open and has the right to end the process.
    unsafe { TerminateProcess(raw(&process), ENDED) }.map_err(|error| failure(&error))
}

#[must_use]
pub fn at_the_other_end(client: SocketAddr, listener: SocketAddr) -> Option<Process> {
    let id = client_process(&tcp_rows()?, client, listener)?;
    let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let found = Process {
        user_sid: user_sid(&process).ok()?,
        image_path: image_path(&process)?,
    };
    (client_process(&tcp_rows()?, client, listener) == Some(id)).then_some(found)
}

pub fn own_sid() -> io::Result<Sid> {
    // SAFETY: the pseudo handle of the current process is always valid.
    process_sid(unsafe { GetCurrentProcess() })
}

pub fn is_elevated() -> io::Result<bool> {
    // SAFETY: the pseudo handle is always valid and the call stores a new handle.
    let token =
        opened(|token| unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, token) })?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = u32::try_from(size_of_val(&elevation)).map_err(io::Error::other)?;
    // SAFETY: the pointer and the length describe a live local of the type that this class fills.
    unsafe {
        GetTokenInformation(
            raw(&token),
            TokenElevation,
            Some((&raw mut elevation).cast()),
            length,
            &raw mut length,
        )
    }
    .map_err(|error| failure(&error))?;
    Ok(elevation.TokenIsElevated != 0)
}

fn open(id: u32, rights: PROCESS_ACCESS_RIGHTS) -> io::Result<OwnedHandle> {
    // SAFETY: the call takes no pointers and returns a new handle.
    unsafe { owned(OpenProcess(rights, false, id)) }
}

fn open_present(id: u32, rights: PROCESS_ACCESS_RIGHTS) -> io::Result<Option<OwnedHandle>> {
    let absent = Some(ERROR_INVALID_PARAMETER.0.cast_signed());
    match open(id, rights) {
        Err(error) if error.raw_os_error() == absent => Ok(None),
        result => result.map(Some),
    }
}

fn has_ended(process: &OwnedHandle) -> io::Result<bool> {
    let mut code = 0;
    // SAFETY: the handle is open and the result goes to a live local.
    unsafe { GetExitCodeProcess(raw(process), &raw mut code) }.map_err(|error| failure(&error))?;
    Ok(code != STILL_ACTIVE.0.cast_unsigned())
}

fn started(process: &OwnedHandle) -> io::Result<u64> {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the handle is open and all results go to live locals.
    unsafe { GetProcessTimes(raw(process), created, exited, kernel, user) }
        .map_err(|error| failure(&error))?;
    let created = times[0];
    Ok(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

fn image_path(process: &OwnedHandle) -> Option<String> {
    let mut path = vec![0; MAX_PATH_UNITS];
    let mut length = u32::try_from(path.len()).ok()?;
    // SAFETY: the handle is open and the length is the size of the live buffer.
    unsafe {
        QueryFullProcessImageNameW(
            raw(process),
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &raw mut length,
        )
    }
    .ok()?;
    String::from_utf16(path.get(..length as usize)?).ok()
}

fn user_sid(process: &impl AsRawHandle) -> io::Result<Sid> {
    process_sid(raw(process))
}

fn process_sid(process: HANDLE) -> io::Result<Sid> {
    // SAFETY: the handle is open and the call stores a new handle.
    let token = opened(|token| unsafe { OpenProcessToken(process, TOKEN_QUERY, token) })?;
    token_user(&token)
}

pub(super) fn token_user(token: &OwnedHandle) -> io::Result<Sid> {
    let mut buffer = [0_u64; 32];
    let mut length = 0;
    // SAFETY: the pointer and the length describe the live buffer, which is aligned for the structure.
    unsafe {
        GetTokenInformation(
            raw(token),
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            u32::try_from(size_of_val(&buffer)).map_err(io::Error::other)?,
            &raw mut length,
        )
    }
    .map_err(|error| failure(&error))?;
    // SAFETY: the call succeeded, so the buffer starts with this structure and holds the identifier it points to.
    unsafe { sid((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}
