use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, TcpListener, TcpStream};

use windows_owner::{process, socket};

#[test]
fn the_other_end_of_a_connection_is_this_program() {
    let listener = socket::listen(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).expect("listener");
    let address = listener.local_addr().expect("address");
    let stream = TcpStream::connect(address).expect("stream");
    let client = stream.local_addr().expect("client");
    let found = process::at_the_other_end(client, address).expect("process");
    let program = std::env::current_exe().expect("program");
    assert_eq!(found.user_sid, process::own_sid().expect("user"));
    assert!(
        found
            .image_path
            .eq_ignore_ascii_case(program.to_str().expect("path"))
    );
    drop(stream);
    assert_eq!(process::at_the_other_end(client, address), None);
}

#[test]
fn an_address_in_use_is_not_shared() {
    let listener = socket::listen(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).expect("listener");
    let address = listener.local_addr().expect("address");
    let std::net::SocketAddr::V4(address) = address else {
        panic!("not an IPv4 address");
    };
    assert!(socket::listen(address).is_err());
    let everywhere = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, address.port());
    assert!(socket::listen(everywhere).is_err());
}

#[test]
fn every_listener_of_a_port_is_found_with_its_program() {
    let listener = socket::listen(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).expect("listener");
    let address = listener.local_addr().expect("address");
    let second = TcpListener::bind((Ipv6Addr::LOCALHOST, address.port())).expect("second");
    let mut found = socket::listening_on(address.port()).expect("table");
    found.sort_by_key(|listening| listening.address);
    let addresses: Vec<_> = found.iter().map(|listening| listening.address).collect();
    assert_eq!(addresses, [address, second.local_addr().expect("address")]);
    assert!(
        found
            .iter()
            .all(|listening| listening.process == std::process::id())
    );
}
