use std::collections::HashMap;
use std::time::Duration;

use hub_protocol::common::{Signal, SignalAck};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::TransportError;

const CAPACITY: usize = 32;
const ACK_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct Outgoing {
    pub(super) signal: Signal,
    acknowledged: oneshot::Sender<()>,
}

pub(super) struct Outbox(mpsc::Sender<Outgoing>);

pub(super) fn channel() -> (Outbox, mpsc::Receiver<Outgoing>) {
    let (sender, receiver) = mpsc::channel(CAPACITY);
    (Outbox(sender), receiver)
}

impl Outbox {
    pub(super) async fn send(&self, signal: Signal) -> Result<(), TransportError> {
        let (acknowledged, answer) = oneshot::channel();
        self.0
            .try_send(Outgoing {
                signal,
                acknowledged,
            })
            .map_err(|_| TransportError::Unreachable)?;
        match timeout(ACK_TIMEOUT, answer).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) | Err(_) => Err(TransportError::Unreachable),
        }
    }
}

#[derive(Default)]
pub(super) struct Unacknowledged(HashMap<Vec<u8>, oneshot::Sender<()>>);

impl Unacknowledged {
    pub(super) fn admit(&mut self, outgoing: Outgoing) -> Option<Signal> {
        self.0.retain(|_, waiting| !waiting.is_closed());
        if outgoing.acknowledged.is_closed() || self.0.len() >= CAPACITY {
            return None;
        }
        self.0
            .insert(outgoing.signal.signal_id.clone(), outgoing.acknowledged);
        Some(outgoing.signal)
    }

    pub(super) fn settle(&mut self, ack: &SignalAck) {
        if let Some(waiting) = self.0.remove(&ack.signal_id) {
            let _gone = waiting.send(());
        }
    }
}
