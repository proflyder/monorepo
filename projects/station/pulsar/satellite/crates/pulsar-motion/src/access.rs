use std::net::IpAddr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    PrivateNetwork,
    Only(Vec<IpAddr>),
}

impl Access {
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        let peers: Vec<IpAddr> = value
            .unwrap_or_default()
            .split(',')
            .filter_map(|part| part.trim().parse().ok())
            .collect();
        if peers.is_empty() {
            return Self::PrivateNetwork;
        }
        Self::Only(peers)
    }

    #[must_use]
    pub fn permits(&self, peer: IpAddr) -> bool {
        match self {
            Self::Only(peers) => peers.contains(&peer.to_canonical()),
            Self::PrivateNetwork => private(peer.to_canonical()),
        }
    }
}

fn private(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn an_allow_list_admits_only_its_peers() {
        let access = Access::parse(Some(" 192.0.2.27 , junk"));
        assert_eq!(access, Access::Only(vec![ip("192.0.2.27")]));
        assert!(access.permits(ip("192.0.2.27")));
        assert!(access.permits(ip("::ffff:192.0.2.27")));
        assert!(!access.permits(ip("192.0.2.28")));
        assert!(!access.permits(ip("127.0.0.1")));
    }

    #[test]
    fn without_a_list_only_private_peers_pass() {
        let access = Access::parse(None);
        assert_eq!(access, Access::parse(Some("")));
        assert!(access.permits(ip("10.1.2.3")));
        assert!(access.permits(ip("127.0.0.1")));
        assert!(access.permits(ip("fe80::1")));
        assert!(!access.permits(ip("8.8.8.8")));
        assert!(!access.permits(ip("2001:4860::1")));
    }
}
