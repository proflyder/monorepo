use std::net::{SocketAddr, SocketAddrV4};

use hub_connector::LoopbackPeer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpRow {
    pub local: SocketAddrV4,
    pub remote: SocketAddrV4,
    pub established: bool,
    pub process: u32,
}

#[must_use]
pub fn client_process(rows: &[TcpRow], peer: LoopbackPeer) -> Option<u32> {
    let (SocketAddr::V4(client), SocketAddr::V4(listener)) = (peer.client, peer.listener) else {
        return None;
    };
    let mut matching = rows
        .iter()
        .filter(|row| row.local == client && row.remote == listener);
    match (matching.next(), matching.next()) {
        (Some(row), None) if row.established && row.process != 0 => Some(row.process),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: ([u8; 4], u16) = ([127, 0, 0, 1], 50_000);
    const LISTENER: ([u8; 4], u16) = ([127, 0, 0, 2], 41_000);

    fn row(local: ([u8; 4], u16), remote: ([u8; 4], u16), process: u32) -> TcpRow {
        TcpRow {
            local: SocketAddrV4::new(local.0.into(), local.1),
            remote: SocketAddrV4::new(remote.0.into(), remote.1),
            established: true,
            process,
        }
    }

    fn found(rows: &[TcpRow]) -> Option<u32> {
        let peer = LoopbackPeer {
            client: CLIENT.into(),
            listener: LISTENER.into(),
        };
        client_process(rows, peer)
    }

    #[test]
    fn the_client_end_decides_and_not_the_own_end() {
        let own_end = row(LISTENER, CLIENT, 7);
        let same_port_elsewhere = row(CLIENT, ([127, 0, 0, 3], 41_000), 8);
        let client_end = row(CLIENT, LISTENER, 9);
        assert_eq!(found(&[own_end, same_port_elsewhere, client_end]), Some(9));
        assert_eq!(found(&[own_end, same_port_elsewhere]), None);
    }

    #[test]
    fn closed_ownerless_and_doubled_rows_are_unknown() {
        let client = row(CLIENT, LISTENER, 9);
        let closed = TcpRow {
            established: false,
            ..client
        };
        assert_eq!(found(&[]), None);
        assert_eq!(found(&[closed]), None);
        assert_eq!(found(&[row(CLIENT, LISTENER, 0)]), None);
        assert_eq!(found(&[client, client]), None);
    }
}
