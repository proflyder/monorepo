use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::os::windows::io::{AsRawHandle, OwnedHandle};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, LocalFree};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use super::error::failure;
use super::handle::{opened, owned, raw};
use crate::tcp::{TcpRow, client_process};

const MAX_PATH_UNITS: usize = 32 * 1024;
const TABLE_ATTEMPTS: usize = 4;
const TABLE_RESERVE: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub user_sid: String,
    pub image_path: String,
}

#[must_use]
pub fn at_the_other_end(client: SocketAddr, listener: SocketAddr) -> Option<Process> {
    let id = client_process(&tcp_rows()?, client, listener)?;
    let process = open(id).ok()?;
    let found = Process {
        user_sid: user_sid(&process).ok()?,
        image_path: image_path(&process)?,
    };
    (client_process(&tcp_rows()?, client, listener) == Some(id)).then_some(found)
}

pub fn own_sid() -> io::Result<String> {
    // SAFETY: the pseudo handle of the current process is always valid.
    process_sid(unsafe { GetCurrentProcess() })
}

fn open(id: u32) -> io::Result<OwnedHandle> {
    // SAFETY: the call takes no pointers and returns a new handle.
    unsafe { owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)) }
}

fn tcp_rows() -> Option<Vec<TcpRow>> {
    let row_bytes = size_of::<MIB_TCPROW_OWNER_PID>();
    let mut bytes = 0;
    for _ in 0..TABLE_ATTEMPTS {
        let mut buffer = vec![0_u32; (bytes as usize).div_ceil(4) + TABLE_RESERVE];
        bytes = u32::try_from(buffer.len() * 4).ok()?;
        // SAFETY: the length is the size of the live buffer.
        let result = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &raw mut bytes,
                false,
                AF_INET.0.into(),
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER.0 {
            continue;
        }
        if result != 0 {
            return None;
        }
        let (count, rows) = buffer.split_first()?;
        let rows = rows
            .chunks_exact(row_bytes / 4)
            .take(*count as usize)
            .map(row);
        return Some(rows.collect());
    }
    None
}

fn row(words: &[u32]) -> TcpRow {
    let address = |address: u32, port: u32| {
        let [first, second, ..] = port.to_ne_bytes();
        SocketAddrV4::new(
            Ipv4Addr::from(address.to_ne_bytes()),
            u16::from_be_bytes([first, second]),
        )
    };
    TcpRow {
        established: i32::try_from(words[0]) == Ok(MIB_TCP_STATE_ESTAB.0),
        local: address(words[1], words[2]),
        remote: address(words[3], words[4]),
        process: words[5],
    }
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

fn user_sid(process: &impl AsRawHandle) -> io::Result<String> {
    process_sid(raw(process))
}

fn process_sid(process: HANDLE) -> io::Result<String> {
    // SAFETY: the handle is open and the call stores a new handle.
    let token = opened(|token| unsafe { OpenProcessToken(process, TOKEN_QUERY, token) })?;
    token_user(&token)
}

pub(super) fn token_user(token: &OwnedHandle) -> io::Result<String> {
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
    unsafe { sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

pub(super) unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller passes a valid identifier and the result goes to a live local.
    unsafe { ConvertSidToStringSidW(sid, &raw mut text) }.map_err(|error| failure(&error))?;
    // SAFETY: the call succeeded, so the text ends with a zero.
    let copied = unsafe { text.to_string() };
    // SAFETY: Windows allocated the text for this call and nothing uses it any more.
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    copied.map_err(io::Error::other)
}
