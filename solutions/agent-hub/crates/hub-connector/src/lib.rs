use std::net::SocketAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopbackPeer {
    pub client: SocketAddr,
    pub listener: SocketAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    AllowedApp,
    OtherApp,
    Unknown,
}

impl Owner {
    #[must_use]
    pub const fn may_connect(self) -> bool {
        matches!(self, Self::AllowedApp)
    }
}

pub trait OwnerCheck: Send + Sync + 'static {
    fn owner(&self, peer: LoopbackPeer) -> Owner;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_owner_is_refused() {
        assert!(Owner::AllowedApp.may_connect());
        assert!(!Owner::OtherApp.may_connect());
        assert!(!Owner::Unknown.may_connect());
    }
}
