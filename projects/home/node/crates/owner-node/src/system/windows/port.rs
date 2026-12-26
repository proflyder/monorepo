use std::net::{Ipv4Addr, SocketAddr};

use anyhow::ensure;
use node_release::system::System;
use windows_owner::socket::{Listening, listening_on};

pub fn only_listener(_: &dyn System, port: u16, family: &[u32]) -> anyhow::Result<()> {
    check(&listening_on(port)?, port, family)
}

fn check(listening: &[Listening], port: u16, family: &[u32]) -> anyhow::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    ensure!(
        listening
            .iter()
            .all(|found| found.address == address && family.contains(&found.process)),
        "the port belongs to another process or is open to the network"
    );
    ensure!(
        listening.len() == 1,
        "{} listeners have the port",
        listening.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_foreign_or_open_listener_is_found() {
        let found = |address: &str, process| Listening {
            address: address.parse().expect("address"),
            process,
        };
        let own = found("127.0.0.1:3783", 70);
        assert!(check(&[own], 3783, &[69, 70]).is_ok());
        for listening in [
            vec![],
            vec![found("127.0.0.1:3783", 71)],
            vec![found("0.0.0.0:3783", 70)],
            vec![own, found("[::]:3783", 70)],
        ] {
            assert!(check(&listening, 3783, &[70]).is_err(), "{listening:?}");
        }
    }
}
