use std::io;
use std::net::{SocketAddrV4, TcpListener};
use std::os::windows::io::{FromRawSocket as _, OwnedSocket};

use windows::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, IN_ADDR_0, IPPROTO_TCP, SO_EXCLUSIVEADDRUSE, SOCK_STREAM, SOCKADDR,
    SOCKADDR_IN, SOCKET, SOL_SOCKET, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSASocketW,
    bind, listen as start_listening, setsockopt,
};

use super::error::failure;
pub use super::table::{Listening, listening_on};

const BACKLOG: i32 = 128;

pub fn listen(address: SocketAddrV4) -> io::Result<TcpListener> {
    start_sockets()?;
    // SAFETY: no protocol description is passed; the call returns a new socket.
    let socket = unsafe {
        WSASocketW(
            i32::from(AF_INET.0),
            SOCK_STREAM.0,
            IPPROTO_TCP.0,
            None,
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    }
    .map_err(|error| failure(&error))?;
    // SAFETY: the socket was just created and nothing else closes it.
    let owned = unsafe { OwnedSocket::from_raw_socket(socket.0 as u64) };
    listen_exclusively(socket, address)?;
    Ok(owned.into())
}

fn start_sockets() -> io::Result<()> {
    std::net::UdpSocket::bind("127.0.0.1:0").map(drop)
}

fn listen_exclusively(socket: SOCKET, address: SocketAddrV4) -> io::Result<()> {
    let name = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: address.port().to_be(),
        sin_addr: IN_ADDR {
            S_un: IN_ADDR_0 {
                S_addr: u32::from_ne_bytes(address.ip().octets()),
            },
        },
        sin_zero: [0; 8],
    };
    let length = i32::try_from(size_of::<SOCKADDR_IN>()).map_err(io::Error::other)?;
    let exclusive = 1_i32.to_ne_bytes();
    // SAFETY: the socket is open; the option and the address are live locals passed with their sizes.
    unsafe {
        checked(setsockopt(
            socket,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            Some(&exclusive),
        ))?;
        checked(bind(socket, (&raw const name).cast::<SOCKADDR>(), length))?;
        checked(start_listening(socket, BACKLOG))
    }
}

fn checked(result: i32) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
