use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use serde_json::Value;
use tokio::sync::mpsc;

const FRAME_BUFFER: usize = 64;

pub type Frames = mpsc::Sender<Bytes>;

#[must_use]
pub fn frame(event: Option<&str>, data: &Value) -> Bytes {
    let prefix = event
        .map(|name| format!("event: {name}\n"))
        .unwrap_or_default();
    Bytes::from(format!("{prefix}data: {data}\n\n"))
}

#[must_use]
pub fn done() -> Bytes {
    Bytes::from_static(b"data: [DONE]\n\n")
}

#[must_use]
pub fn channel() -> (Frames, mpsc::Receiver<Bytes>) {
    mpsc::channel(FRAME_BUFFER)
}

#[must_use]
pub fn response(receiver: mpsc::Receiver<Bytes>) -> Response {
    let stream = futures::stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, std::convert::Infallible>(bytes), receiver))
    });
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}
