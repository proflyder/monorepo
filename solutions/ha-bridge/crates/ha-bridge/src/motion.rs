use std::io;
use std::time::Duration;

use axum::body::{Body, Bytes};
use futures_util::{Stream, StreamExt as _, stream};
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_util::codec::{BytesCodec, FramedRead};

pub const CONTENT_TYPE: &str = "application/x-bulb-motion";
const PATH: &str = "/v1/motion";
const HEAD_LIMIT: usize = 2048;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
pub const SILENCE_LIMIT: Duration = Duration::from_secs(4);

pub async fn open(address: &str) -> io::Result<Body> {
    let mut station = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "station connect timeout"))??;
    keep_alive(&station);
    station
        .write_all(
            format!("GET {PATH} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await?;
    let rest = tokio::time::timeout(CONNECT_TIMEOUT, read_head(&mut station))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "station header timeout"))??;
    let head = stream::iter((!rest.is_empty()).then(|| Ok(Bytes::from(rest))));
    Ok(Body::from_stream(
        head.chain(watched(station, SILENCE_LIMIT)),
    ))
}

fn keep_alive(station: &TcpStream) {
    let socket = SockRef::from(station);
    let _ = socket.set_tcp_nodelay(true);
    let keepalive = TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(3));
    let _ = socket.set_tcp_keepalive(&keepalive);
}

fn watched(station: TcpStream, limit: Duration) -> impl Stream<Item = io::Result<Bytes>> {
    let frames = FramedRead::new(station, BytesCodec::new());
    stream::unfold(Some(frames), move |frames| async move {
        let mut frames = frames?;
        match tokio::time::timeout(limit, frames.next()).await {
            Ok(Some(chunk)) => Some((chunk.map(tokio_util::bytes::BytesMut::freeze), Some(frames))),
            Ok(None) => None,
            Err(_) => Some((
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "station went silent",
                )),
                None,
            )),
        }
    })
}

async fn read_head(station: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(256);
    let mut chunk = [0u8; 256];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            return accept(&buf[..end]).map(|()| buf[end + 4..].to_vec());
        }
        if buf.len() > HEAD_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "station header too long",
            ));
        }
        let n = station.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "station closed",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn accept(head: &[u8]) -> io::Result<()> {
    let status = head.split(|b| *b == b' ').nth(1).unwrap_or_default();
    if status == b"200" {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "station answered {}",
        String::from_utf8_lossy(status)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tokio::net::TcpListener;

    async fn station(reply: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 512];
            let n = socket.read(&mut request).await.unwrap();
            assert!(request[..n].starts_with(b"GET /v1/motion HTTP/1.1\r\n"));
            socket.write_all(reply).await.unwrap();
        });
        address
    }

    #[tokio::test]
    async fn relays_the_station_body_after_its_header() {
        let address = station(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/x-bulb-motion\r\n\r\nBM\x01\x02",
        )
        .await;
        let body = open(&address).await.unwrap();
        assert_eq!(to_bytes(body, 1024).await.unwrap().as_ref(), b"BM\x01\x02");
    }

    #[tokio::test]
    async fn refuses_a_station_error() {
        let address = station(b"HTTP/1.1 503 Service Unavailable\r\n\r\n").await;
        let error = open(&address).await.unwrap_err();
        assert!(error.to_string().contains("503"));
    }

    #[tokio::test]
    async fn a_silent_station_ends_the_stream_with_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let held = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket.write_all(b"BM").await.unwrap();
            tokio::time::sleep(Duration::from_secs(3600)).await;
            drop(socket);
        });
        let station = TcpStream::connect(address).await.unwrap();
        let mut body = std::pin::pin!(watched(station, Duration::from_millis(200)));
        assert_eq!(body.next().await.unwrap().unwrap().as_ref(), b"BM");
        let error = body.next().await.unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(body.next().await.is_none());
        held.abort();
    }

    #[tokio::test]
    async fn unreachable_station_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        assert!(open(&address).await.is_err());
    }
}
