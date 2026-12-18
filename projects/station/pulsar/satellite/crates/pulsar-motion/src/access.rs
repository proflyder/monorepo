use std::net::IpAddr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    LoopbackOnly,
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
            return Self::LoopbackOnly;
        }
        Self::Only(peers)
    }

    #[must_use]
    pub fn permits(&self, peer: IpAddr) -> bool {
        match self {
            Self::Only(peers) => peers.contains(&peer.to_canonical()),
            Self::LoopbackOnly => peer.to_canonical().is_loopback(),
        }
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
    fn without_a_list_only_loopback_passes() {
        let access = Access::parse(None);
        assert_eq!(access, Access::LoopbackOnly);
        assert_eq!(access, Access::parse(Some(" , junk")));
        assert!(access.permits(ip("127.0.0.1")));
        assert!(access.permits(ip("::1")));
        assert!(access.permits(ip("::ffff:127.0.0.1")));
        assert!(!access.permits(ip("192.0.2.27")));
        assert!(!access.permits(ip("10.1.2.3")));
        assert!(!access.permits(ip("fe80::1")));
        assert!(!access.permits(ip("8.8.8.8")));
    }
}
