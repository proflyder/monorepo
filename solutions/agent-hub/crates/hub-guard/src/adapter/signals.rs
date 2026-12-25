use std::sync::Arc;
use std::time::Duration;

use hub_protocol::adapter::adapter_to_guard::Body;
use hub_protocol::adapter::{AdapterSignal, GuardToAdapter};
use hub_protocol::common::{SignalAck, VersionRange};
use hub_protocol::contract::ADAPTER_VERSIONS;
use hub_protocol::key::{AppId, NodeId};
use hub_protocol::port::SignalSink;
use hub_protocol::signal::from_adapter;
use hub_transport::ByteStream;
use tokio::io::{AsyncRead, split};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::channel::{AdapterError, AdapterReader, send_all};
use crate::metrics::Metrics;

const QUEUE: usize = 32;
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(10);

pub struct SignalDelivery<K> {
    pub node: NodeId,
    pub sink: K,
    pub metrics: Arc<Metrics>,
}

pub async fn serve<K: SignalSink>(
    delivery: Arc<SignalDelivery<K>>,
    app: AppId,
    stream: Box<dyn ByteStream>,
) {
    let (reader, writer) = split(stream);
    let (acknowledge, acknowledgements) = mpsc::channel(QUEUE);
    let (queue, mut waiting) = mpsc::channel::<AdapterSignal>(QUEUE);
    let deliver = async {
        while let Some(signal) = waiting.recv().await {
            if let Some(confirmation) = delivery.deliver(&app, signal).await
                && acknowledge.send(confirmation).await.is_err()
            {
                break;
            }
        }
    };
    tracing::info!(%app, "the signal adapter connected");
    tokio::select! {
        () = send_all(writer, acknowledgements) => {}
        () = deliver => {}
        error = receive(AdapterReader::new(reader), &queue) => {
            tracing::info!(%app, %error, "the signal adapter left");
        }
    }
}

async fn receive<R: AsyncRead + Unpin>(
    mut reader: AdapterReader<R>,
    queue: &mpsc::Sender<AdapterSignal>,
) -> AdapterError {
    loop {
        match reader.next().await.map(|frame| frame.body) {
            Ok(Some(Body::Signal(signal))) => {
                if queue.try_send(*signal).is_err() {
                    tracing::warn!("too many waiting signals, one is left to the adapter");
                }
            }
            Ok(Some(Body::Task(_))) => return AdapterError::Mode,
            Ok(None) => tracing::debug!("the adapter sent an unknown message"),
            Err(error) => return error,
        }
    }
}

impl<K: SignalSink> SignalDelivery<K> {
    async fn deliver(&self, app: &AppId, signal: AdapterSignal) -> Option<GuardToAdapter> {
        let signal = from_adapter(&self.node, signal)
            .inspect_err(|error| tracing::warn!(%app, %error, "a signal is not valid"))
            .ok()?;
        let signal_id = signal.signal_id.clone();
        let delivered = matches!(
            timeout(DELIVERY_TIMEOUT, self.sink.deliver(signal)).await,
            Ok(Ok(()))
        );
        self.metrics.signal(delivered);
        delivered.then(|| GuardToAdapter {
            versions: VersionRange::from(ADAPTER_VERSIONS).into(),
            body: SignalAck {
                signal_id,
                ..SignalAck::default()
            }
            .into(),
            ..GuardToAdapter::default()
        })
    }
}
