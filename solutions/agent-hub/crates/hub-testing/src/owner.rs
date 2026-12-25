use hub_connector::{LoopbackPeer, Owner, OwnerCheck};

#[derive(Clone, Copy, Debug)]
pub struct FixedOwner(pub Owner);

impl OwnerCheck for FixedOwner {
    fn owner(&self, _peer: LoopbackPeer) -> Owner {
        self.0
    }
}
