use crate::adapter::AdapterSignal;
use crate::common::{Signal, SignalKind};
use crate::contract::{SIGNAL_ID_BYTES, SIGNAL_REF_BYTES};
use crate::key::NodeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignalError {
    #[error("the signal names another node")]
    ForeignNode,
    #[error("the signal kind is unknown")]
    Kind,
    #[error("a signal identifier or reference has a wrong length")]
    Length,
}

pub fn from_adapter(node: &NodeId, signal: AdapterSignal) -> Result<Signal, SignalError> {
    let signal = Signal {
        signal_id: signal.signal_id,
        kind: signal.kind,
        node_id: node.to_string(),
        r#ref: signal.r#ref,
        occurred_at_unix_ms: signal.occurred_at_unix_ms,
        ..Signal::default()
    };
    accept(node, signal)
}

pub fn accept(node: &NodeId, signal: Signal) -> Result<Signal, SignalError> {
    if signal.node_id != node.as_str() {
        return Err(SignalError::ForeignNode);
    }
    if signal
        .kind
        .as_known()
        .is_none_or(|kind| kind == SignalKind::SIGNAL_KIND_UNSPECIFIED)
    {
        return Err(SignalError::Kind);
    }
    if signal.signal_id.len() != SIGNAL_ID_BYTES || signal.r#ref.len() != SIGNAL_REF_BYTES {
        return Err(SignalError::Length);
    }
    Ok(Signal {
        signal_id: signal.signal_id,
        kind: signal.kind,
        node_id: signal.node_id,
        r#ref: signal.r#ref,
        occurred_at_unix_ms: signal.occurred_at_unix_ms,
        ..Signal::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn adapter_signal() -> AdapterSignal {
        AdapterSignal {
            signal_id: vec![1; SIGNAL_ID_BYTES],
            kind: SignalKind::SIGNAL_KIND_FINISHED.into(),
            r#ref: vec![2; SIGNAL_REF_BYTES],
            occurred_at_unix_ms: 5,
            ..AdapterSignal::default()
        }
    }

    #[test]
    fn the_guard_stamps_its_own_node() {
        let node = NodeId::parse(NODE).expect("node");
        let signal = from_adapter(&node, adapter_signal()).expect("signal");
        assert_eq!(signal.node_id, NODE);
        assert!(accept(&node, signal.clone()).is_ok());
        let other = NodeId::parse(OTHER).expect("node");
        assert_eq!(accept(&other, signal), Err(SignalError::ForeignNode));
    }

    #[test]
    fn a_signal_has_no_room_for_content() {
        let node = NodeId::parse(NODE).expect("node");
        let long_ref = AdapterSignal {
            r#ref: b"a title that must not leave the node".to_vec(),
            ..adapter_signal()
        };
        assert_eq!(from_adapter(&node, long_ref), Err(SignalError::Length));
        let unknown = AdapterSignal {
            kind: 99.into(),
            ..adapter_signal()
        };
        assert_eq!(from_adapter(&node, unknown), Err(SignalError::Kind));
    }
}
