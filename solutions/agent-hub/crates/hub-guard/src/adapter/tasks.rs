use std::sync::Arc;

use hub_protocol::adapter::adapter_to_guard::Body;
use hub_transport::ByteStream;
use tokio::io::{AsyncRead, split};
use tokio::sync::mpsc;

use super::channel::{AdapterError, AdapterReader, send_all};
use super::link::AdapterLink;

const QUEUE: usize = 32;

struct Attached(Arc<AdapterLink>);

impl Drop for Attached {
    fn drop(&mut self) {
        self.0.detach();
    }
}

pub fn serve(
    link: Arc<AdapterLink>,
    stream: Box<dyn ByteStream>,
) -> impl Future<Output = ()> + Send + 'static {
    let (reader, writer) = split(stream);
    let (outbox, calls) = mpsc::channel(QUEUE);
    link.attach(outbox);
    let attached = Attached(link);
    tracing::info!("the task adapter connected");
    async move {
        tokio::select! {
            () = send_all(writer, calls) => {}
            error = receive(AdapterReader::new(reader), &attached.0) => {
                tracing::info!(%error, "the task adapter left");
            }
        }
    }
}

async fn receive<R: AsyncRead + Unpin>(
    mut reader: AdapterReader<R>,
    link: &AdapterLink,
) -> AdapterError {
    loop {
        match reader.next().await {
            Ok(frame) => match frame.body {
                Some(Body::Task(response)) => link.answer(frame.request_id, *response),
                Some(Body::Signal(_)) => return AdapterError::Mode,
                None => tracing::debug!("the adapter sent an unknown message"),
            },
            Err(error) => return error,
        }
    }
}
