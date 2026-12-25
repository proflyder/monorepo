use hub_protocol::common::Signal;
use hub_protocol::key::NodeId;
use hub_transport::{RelayDialer, TransportError, Tunnel};
use tokio::io::{DuplexStream, duplex};
use tokio::sync::{Mutex, mpsc};

use crate::DUPLEX_BYTES;

#[derive(Debug)]
pub struct MemoryTunnel {
    streams: Mutex<mpsc::UnboundedReceiver<DuplexStream>>,
    signals: mpsc::UnboundedSender<Signal>,
}

#[derive(Debug)]
pub struct MemoryRelay {
    node: NodeId,
    streams: mpsc::UnboundedSender<DuplexStream>,
    signals: Mutex<mpsc::UnboundedReceiver<Signal>>,
}

#[must_use]
pub fn memory_tunnel(node: NodeId) -> (MemoryTunnel, MemoryRelay) {
    let (stream_sender, stream_receiver) = mpsc::unbounded_channel();
    let (signal_sender, signal_receiver) = mpsc::unbounded_channel();
    let tunnel = MemoryTunnel {
        streams: Mutex::new(stream_receiver),
        signals: signal_sender,
    };
    let relay = MemoryRelay {
        node,
        streams: stream_sender,
        signals: Mutex::new(signal_receiver),
    };
    (tunnel, relay)
}

impl MemoryRelay {
    pub async fn next_signal(&self) -> Option<Signal> {
        self.signals.lock().await.recv().await
    }
}

impl Tunnel for MemoryTunnel {
    type Stream = DuplexStream;

    async fn accept(&self) -> Result<DuplexStream, TransportError> {
        self.streams
            .lock()
            .await
            .recv()
            .await
            .ok_or(TransportError::Closed)
    }

    async fn send_signal(&self, signal: Signal) -> Result<(), TransportError> {
        self.signals
            .send(signal)
            .map_err(|_| TransportError::Closed)
    }
}

impl RelayDialer for MemoryRelay {
    type Stream = DuplexStream;

    async fn dial(&self, node: &NodeId) -> Result<DuplexStream, TransportError> {
        if *node != self.node {
            return Err(TransportError::NodeOffline);
        }
        let (client, guard) = duplex(DUPLEX_BYTES);
        self.streams
            .send(guard)
            .map_err(|_| TransportError::NodeOffline)?;
        Ok(client)
    }
}
