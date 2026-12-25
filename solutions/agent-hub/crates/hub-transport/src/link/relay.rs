use bytes::Bytes;
use h2::client::{self, SendRequest};
use http::{Method, Request, StatusCode};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use super::{
    CONNECTION_WINDOW, LinkClosed, LinkStream, MAX_HEADER_BYTES, OPEN_TIMEOUT, Purpose,
    SEND_BUFFER, STREAM_WINDOW, heartbeat,
};
use crate::ByteStream;

#[derive(Debug)]
pub struct RelayLink {
    requests: SendRequest<Bytes>,
    closed: CancellationToken,
    _driver: AbortOnDropHandle<()>,
}

impl RelayLink {
    pub async fn open(io: impl ByteStream) -> Result<(Self, LinkStream), LinkClosed> {
        let (requests, mut connection) = client::Builder::new()
            .enable_push(false)
            .initial_window_size(STREAM_WINDOW)
            .initial_connection_window_size(CONNECTION_WINDOW)
            .max_header_list_size(MAX_HEADER_BYTES)
            .max_send_buffer_size(SEND_BUFFER)
            .handshake(io)
            .await
            .map_err(|_| LinkClosed)?;
        let pings = connection.ping_pong().ok_or(LinkClosed)?;
        let closed = CancellationToken::new();
        let guard = closed.clone().drop_guard();
        let driver = tokio::spawn(async move {
            let _guard = guard;
            tokio::select! {
                _ = connection => {}
                () = heartbeat::until_silent(pings) => {}
            }
        });
        let link = Self {
            requests,
            closed,
            _driver: AbortOnDropHandle::new(driver),
        };
        let control = link.request(Purpose::Control).await?;
        Ok((link, control))
    }

    pub async fn stream(&self) -> Result<LinkStream, LinkClosed> {
        self.request(Purpose::Client).await
    }

    pub async fn closed(&self) {
        self.closed.cancelled().await;
    }

    async fn request(&self, purpose: Purpose) -> Result<LinkStream, LinkClosed> {
        timeout(OPEN_TIMEOUT, self.exchange(purpose))
            .await
            .map_err(|_| LinkClosed)?
    }

    async fn exchange(&self, purpose: Purpose) -> Result<LinkStream, LinkClosed> {
        let mut requests = self
            .requests
            .clone()
            .ready()
            .await
            .map_err(|_| LinkClosed)?;
        let mut request = Request::new(());
        *request.method_mut() = Method::CONNECT;
        *request.uri_mut() = purpose.uri();
        let (response, sender) = requests
            .send_request(request, false)
            .map_err(|_| LinkClosed)?;
        let response = response.await.map_err(|_| LinkClosed)?;
        if response.status() != StatusCode::OK {
            return Err(LinkClosed);
        }
        Ok(LinkStream::new(sender, response.into_body()))
    }
}
