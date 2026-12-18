use std::io;
use std::time::Duration;

use axum::body::{Body, Bytes};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_util::codec::{BytesCodec, FramedRead};

pub const CONTENT_TYPE: &str = "application/x-bulb-motion";
const PATH: &str = "/v1/motion";
const HEAD_LIMIT: usize = 2048;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub async fn open(address: &str) -> io::Result<Body> {
    let mut station = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "station connect timeout"))??;
    let _ = station.set_nodelay(true);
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
    let body =
        FramedRead::new(station, BytesCodec::new()).map_ok(tokio_util::bytes::BytesMut::freeze);
    Ok(Body::from_stream(head.chain(body)))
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
    async fn unreachable_station_is_an_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        assert!(open(&address).await.is_err());
    }
}
