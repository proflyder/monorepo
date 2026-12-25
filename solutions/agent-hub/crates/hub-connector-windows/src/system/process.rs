use std::net::{Ipv4Addr, SocketAddrV4};

use hub_connector::LoopbackPeer;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use super::text::pointer;
use crate::owner::{Process, ProcessLookup};
use crate::tcp::{TcpRow, client_process};

const MAX_PATH_UNITS: usize = 32 * 1024;
const TABLE_ATTEMPTS: usize = 4;
const TABLE_RESERVE: usize = 64;

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        if let Err(error) = unsafe { CloseHandle(self.0) } {
            tracing::debug!(%error, "a handle was not closed");
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProcesses;

impl ProcessLookup for SystemProcesses {
    fn process(&self, peer: LoopbackPeer) -> Option<Process> {
        let id = client_process(&tcp_rows()?, peer)?;
        let process =
            Owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }.ok()?);
        let found = Process {
            user_sid: user_sid(process.0)?,
            image_path: image_path(process.0)?,
        };
        (client_process(&tcp_rows()?, peer) == Some(id)).then_some(found)
    }
}

pub fn own_sid() -> Option<String> {
    user_sid(unsafe { GetCurrentProcess() })
}

fn tcp_rows() -> Option<Vec<TcpRow>> {
    let row_bytes = size_of::<MIB_TCPROW_OWNER_PID>();
    let mut bytes = 0;
    for _ in 0..TABLE_ATTEMPTS {
        let mut buffer = vec![0_u32; (bytes as usize).div_ceil(4) + TABLE_RESERVE];
        bytes = u32::try_from(buffer.len() * 4).ok()?;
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

fn image_path(process: HANDLE) -> Option<String> {
    let mut path = vec![0; MAX_PATH_UNITS];
    let mut length = u32::try_from(path.len()).ok()?;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            pointer(&mut path),
            &raw mut length,
        )
    }
    .ok()?;
    String::from_utf16(path.get(..length as usize)?).ok()
}

fn user_sid(process: HANDLE) -> Option<String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.ok()?;
    let token = Owned(token);
    let mut buffer = [0_u64; 32];
    let mut length = 0;
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            u32::try_from(size_of_val(&buffer)).ok()?,
            &raw mut length,
        )
    }
    .ok()?;
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut text) }.ok()?;
    let sid = unsafe { text.to_string() }.ok();
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    sid
}
