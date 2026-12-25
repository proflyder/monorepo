use bytes::Bytes;
use h2::server::{self, Connection, SendResponse};
use h2::{Reason, RecvStream};
use http::{Method, Request, Response};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use super::{
    CONNECTION_WINDOW, LinkClosed, LinkStream, MAX_HEADER_BYTES, Purpose, SEND_BUFFER,
    STREAM_WINDOW, heartbeat,
};
use crate::ByteStream;

const CONTROL_STREAMS: u32 = 1;
const PENDING_STREAMS: usize = 16;

#[derive(Debug)]
pub struct NodeLink {
    streams: mpsc::Receiver<LinkStream>,
    finish: CancellationToken,
    _driver: AbortOnDropHandle<()>,
}

impl NodeLink {
    pub async fn accept(
        io: impl ByteStream,
        max_streams: u32,
    ) -> Result<(Self, LinkStream), LinkClosed> {
        let mut connection: Connection<_, Bytes> = server::Builder::new()
            .initial_window_size(STREAM_WINDOW)
            .initial_connection_window_size(CONNECTION_WINDOW)
            .max_header_list_size(MAX_HEADER_BYTES)
            .max_send_buffer_size(SEND_BUFFER)
            .max_concurrent_streams(max_streams.saturating_add(CONTROL_STREAMS))
            .handshake(io)
            .await
            .map_err(|_| LinkClosed)?;
        let pings = connection.ping_pong().ok_or(LinkClosed)?;
        let (stream_sender, streams) = mpsc::channel(PENDING_STREAMS);
        let (control_sender, control) = oneshot::channel();
        let finish = CancellationToken::new();
        let driver = Driver {
            connection,
            control: Some(control_sender),
            streams: stream_sender,
            finish: finish.clone(),
        };
        let driver = tokio::spawn(async move {
            tokio::select! {
                () = driver.run() => {}
                () = heartbeat::until_silent(pings) => {}
            }
        });
        let link = Self {
            streams,
            finish,
            _driver: AbortOnDropHandle::new(driver),
        };
        let control = control.await.map_err(|_| LinkClosed)?;
        Ok((link, control))
    }

    pub async fn stream(&mut self) -> Result<LinkStream, LinkClosed> {
        self.streams.recv().await.ok_or(LinkClosed)
    }

    pub fn finish(&self) {
        self.finish.cancel();
    }
}

struct Driver<S: ByteStream> {
    connection: Connection<S, Bytes>,
    control: Option<oneshot::Sender<LinkStream>>,
    streams: mpsc::Sender<LinkStream>,
    finish: CancellationToken,
}

impl<S: ByteStream> Driver<S> {
    async fn run(mut self) {
        let finish = self.finish.clone();
        let mut finishing = false;
        loop {
            let accepted = tokio::select! {
                accepted = self.connection.accept() => accepted,
                () = finish.cancelled(), if !finishing => {
                    finishing = true;
                    self.connection.graceful_shutdown();
                    continue;
                }
            };
            let Some(Ok((request, response))) = accepted else {
                return;
            };
            if !self.dispatch(request, response) {
                self.connection.abrupt_shutdown(Reason::PROTOCOL_ERROR);
            }
        }
    }

    fn dispatch(
        &mut self,
        request: Request<RecvStream>,
        mut response: SendResponse<Bytes>,
    ) -> bool {
        let purpose = Purpose::of(request.uri()).filter(|_| request.method() == Method::CONNECT);
        match (purpose, self.control.take()) {
            (Some(Purpose::Control), Some(control)) => {
                accept(request, response).is_some_and(|stream| control.send(stream).is_ok())
            }
            (Some(Purpose::Client), None) => {
                match self.streams.try_reserve() {
                    Ok(slot) => {
                        if let Some(stream) = accept(request, response) {
                            slot.send(stream);
                        }
                    }
                    Err(_) => response.send_reset(Reason::REFUSED_STREAM),
                }
                true
            }
            _ => false,
        }
    }
}

fn accept(request: Request<RecvStream>, mut response: SendResponse<Bytes>) -> Option<LinkStream> {
    let sender = response.send_response(Response::new(()), false).ok()?;
    Some(LinkStream::new(sender, request.into_body()))
}
