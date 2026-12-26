use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_ALL, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6};

use super::error::failure;
use crate::tcp::TcpRow;

const ATTEMPTS: usize = 4;
const RESERVE: usize = 64;
const WORD: usize = size_of::<u32>();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listening {
    pub address: SocketAddr,
    pub process: u32,
}

pub fn listening_on(port: u16) -> io::Result<Vec<Listening>> {
    let class = TCP_TABLE_OWNER_PID_LISTENER;
    let mut found = Vec::new();
    for words in rows::<MIB_TCPROW_OWNER_PID>(AF_INET, class)? {
        let row = row(&words);
        found.push(Listening {
            address: row.local.into(),
            process: row.process,
        });
    }
    for words in rows::<MIB_TCP6ROW_OWNER_PID>(AF_INET6, class)? {
        found.push(Listening {
            address: SocketAddrV6::new(address_v6(&words[..4]), port_of(words[5]), 0, words[4])
                .into(),
            process: words[13],
        });
    }
    found.retain(|listening| listening.address.port() == port);
    Ok(found)
}

pub(super) fn tcp_rows() -> Option<Vec<TcpRow>> {
    let rows = rows::<MIB_TCPROW_OWNER_PID>(AF_INET, TCP_TABLE_OWNER_PID_ALL).ok()?;
    Some(rows.iter().map(|words| row(words)).collect())
}

fn rows<Row>(family: ADDRESS_FAMILY, class: TCP_TABLE_CLASS) -> io::Result<Vec<Vec<u32>>> {
    let mut bytes = 0;
    for _ in 0..ATTEMPTS {
        let mut buffer = vec![0_u32; (bytes as usize).div_ceil(WORD) + RESERVE];
        bytes = u32::try_from(buffer.len() * WORD).map_err(io::Error::other)?;
        // SAFETY: the length is the size of the live buffer.
        let result = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &raw mut bytes,
                false,
                u32::from(family.0),
                class,
                0,
            )
        };
        if result == ERROR_INSUFFICIENT_BUFFER.0 {
            continue;
        }
        WIN32_ERROR(result).ok().map_err(|error| failure(&error))?;
        let (count, rows) = buffer.split_first().ok_or(io::ErrorKind::InvalidData)?;
        return Ok(rows
            .chunks_exact(size_of::<Row>() / WORD)
            .take(*count as usize)
            .map(<[u32]>::to_vec)
            .collect());
    }
    Err(io::ErrorKind::ResourceBusy.into())
}

fn row(words: &[u32]) -> TcpRow {
    let address = |address: u32, port: u32| {
        SocketAddrV4::new(Ipv4Addr::from(address.to_ne_bytes()), port_of(port))
    };
    TcpRow {
        established: i32::try_from(words[0]) == Ok(MIB_TCP_STATE_ESTAB.0),
        local: address(words[1], words[2]),
        remote: address(words[3], words[4]),
        process: words[5],
    }
}

fn address_v6(words: &[u32]) -> Ipv6Addr {
    let mut octets = [0; 16];
    for (part, word) in octets.as_chunks_mut::<WORD>().0.iter_mut().zip(words) {
        *part = word.to_ne_bytes();
    }
    octets.into()
}

const fn port_of(word: u32) -> u16 {
    let [first, second, ..] = word.to_ne_bytes();
    u16::from_be_bytes([first, second])
}
