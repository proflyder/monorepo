use hub_protocol::common::{Signal, SignalAck};
use hub_protocol::key::NodeId;
use hub_protocol::port::SignalSink;
use hub_protocol::signal;

pub async fn forward_signal(
    node: &NodeId,
    signal: Signal,
    sink: &impl SignalSink,
) -> Option<SignalAck> {
    let signal = signal::accept(node, signal).ok()?;
    let signal_id = signal.signal_id.clone();
    sink.deliver(signal).await.ok()?;
    Some(SignalAck {
        signal_id,
        ..SignalAck::default()
    })
}

#[cfg(test)]
mod tests {
    use hub_testing::{MemorySignals, signal};

    use super::*;

    #[tokio::test]
    async fn only_a_delivered_signal_of_the_same_node_is_acknowledged() {
        let node = NodeId::parse(&"a".repeat(32)).expect("node");
        let other = NodeId::parse(&"b".repeat(32)).expect("node");
        let signals = MemorySignals::default();
        assert_eq!(forward_signal(&other, signal(&node), &signals).await, None);
        assert_eq!(signals.delivered(), Vec::new());
        let ack = forward_signal(&node, signal(&node), &signals).await;
        assert_eq!(ack.expect("ack").signal_id, signal(&node).signal_id);
        assert_eq!(signals.delivered(), vec![signal(&node)]);
        signals.refuse(true);
        assert_eq!(forward_signal(&node, signal(&node), &signals).await, None);
    }
}
