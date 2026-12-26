mod check;
mod feed;
mod quiet;
mod store;

use hub_protocol::common::SignalKind;

pub use check::ThreadCheck;
pub use feed::Feed;
pub use quiet::Quiet;
pub use store::{Change, Next, QueuedSignal, SignalStore};

use crate::t3::WaitKind;

const fn needs(kind: WaitKind) -> SignalKind {
    match kind {
        WaitKind::Approval => SignalKind::SIGNAL_KIND_NEEDS_APPROVAL,
        WaitKind::Question => SignalKind::SIGNAL_KIND_NEEDS_ANSWER,
    }
}
