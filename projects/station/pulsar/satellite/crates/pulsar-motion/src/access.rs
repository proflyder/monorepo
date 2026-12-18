use std::net::IpAddr;
use std::sync::{Arc, PoisonError, RwLock};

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
    pub fn canonical(&self) -> String {
        match self {
            Self::LoopbackOnly => String::new(),
            Self::Only(peers) => peers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    #[must_use]
    pub fn permits(&self, peer: IpAddr) -> bool {
        match self {
            Self::Only(peers) => peers.contains(&peer.to_canonical()),
            Self::LoopbackOnly => peer.to_canonical().is_loopback(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SharedAccess(Arc<RwLock<Access>>);

impl SharedAccess {
    #[must_use]
    pub fn new(access: Access) -> Self {
        Self(Arc::new(RwLock::new(access)))
    }

    pub fn set(&self, access: Access) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = access;
    }

    #[must_use]
    pub fn get(&self) -> Access {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub fn permits(&self, peer: IpAddr) -> bool {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .permits(peer)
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

    #[test]
    fn the_shared_list_changes_for_new_connections_and_prints_canonically() {
        let shared = SharedAccess::default();
        assert!(!shared.permits(ip("192.0.2.27")));
        shared.set(Access::parse(Some("192.0.2.27, ::ffff:192.0.2.28")));
        assert!(shared.permits(ip("192.0.2.27")));
        assert_eq!(shared.get().canonical(), "192.0.2.27,::ffff:192.0.2.28");
        shared.set(Access::parse(Some("")));
        assert!(!shared.permits(ip("192.0.2.27")));
        assert_eq!(shared.get().canonical(), "");
    }
}
