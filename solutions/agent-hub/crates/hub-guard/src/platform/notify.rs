use std::io;

const SOCKET_VARIABLE: &str = "NOTIFY_SOCKET";

pub fn notify_ready() -> io::Result<()> {
    std::env::var_os(SOCKET_VARIABLE).map_or(Ok(()), |socket| system::send(&socket, b"READY=1"))
}

#[cfg(unix)]
mod system {
    use std::ffi::OsStr;
    use std::io;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::net::{SocketAddr, UnixDatagram};

    pub fn send(socket: &OsStr, message: &[u8]) -> io::Result<()> {
        let address = match socket.as_bytes().split_first() {
            Some((b'@', name)) => abstract_address(name)?,
            _ => SocketAddr::from_pathname(socket)?,
        };
        UnixDatagram::unbound()?
            .send_to_addr(message, &address)
            .map(|_| ())
    }

    #[cfg(target_os = "linux")]
    fn abstract_address(name: &[u8]) -> io::Result<SocketAddr> {
        use std::os::linux::net::SocketAddrExt as _;

        SocketAddr::from_abstract_name(name)
    }

    #[cfg(not(target_os = "linux"))]
    fn abstract_address(_name: &[u8]) -> io::Result<SocketAddr> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_message_reaches_the_socket() {
            let directory = tempfile::tempdir().expect("directory");
            let path = directory.path().join("notify");
            let manager = UnixDatagram::bind(&path).expect("socket");
            send(path.as_os_str(), b"READY=1").expect("sent");
            let mut message = [0; 16];
            let length = manager.recv(&mut message).expect("received");
            assert_eq!(&message[..length], b"READY=1");
            assert!(send(OsStr::new("/nonexistent/notify"), b"READY=1").is_err());
        }
    }
}

#[cfg(not(unix))]
mod system {
    use std::ffi::OsStr;
    use std::io;

    pub fn send(_socket: &OsStr, _message: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
