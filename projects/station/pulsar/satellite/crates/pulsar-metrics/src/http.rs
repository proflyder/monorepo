use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tracing::{info, warn};

use crate::metrics::Metrics;
use crate::system::Collector;

const REQUEST_DEADLINE: Duration = Duration::from_secs(3);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST: usize = 8192;

pub fn spawn(
    port: u16,
    metrics: &'static Metrics,
    permits: impl Fn(IpAddr) -> bool + Send + 'static,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    std::thread::Builder::new()
        .name("metrics-http".into())
        .spawn(move || serve(&listener, metrics, &permits))?;
    info!("metrics: http://0.0.0.0:{port}/metrics");
    Ok(())
}

fn serve(listener: &TcpListener, metrics: &Metrics, permits: &dyn Fn(IpAddr) -> bool) {
    let collector = Collector::new(PathBuf::from("/"));
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if !stream
                    .peer_addr()
                    .is_ok_and(|peer| peer.ip().is_loopback() || permits(peer.ip()))
                {
                    continue;
                }
                if let Err(e) = handle(stream, metrics, &collector) {
                    warn!("metrics: request: {e}");
                }
            }
            Err(e) => warn!("metrics: accept: {e}"),
        }
    }
}

fn handle(mut stream: TcpStream, metrics: &Metrics, collector: &Collector) -> std::io::Result<()> {
    let deadline = Instant::now() + REQUEST_DEADLINE;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut request = Vec::new();
    let mut buf = [0_u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < MAX_REQUEST {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
    }
    let first = request.split(|&b| b == b'\n').next().unwrap_or_default();
    let mut parts = first.split(|&b| b == b' ');
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let (status, content_type, body) = if method == b"GET" && path == b"/metrics" {
        let sample = collector.sample();
        (
            "200 OK",
            "text/plain; version=0.0.4; charset=utf-8",
            metrics.render(&sample),
        )
    } else if method == b"GET" && path == b"/" {
        (
            "200 OK",
            "text/plain; charset=utf-8",
            "pulsar metrics: GET /metrics\n".to_owned(),
        )
    } else {
        ("404 Not Found", "text/plain; charset=utf-8", String::new())
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\n\r\n";

    fn start(permits: impl Fn(IpAddr) -> bool + Send + 'static) -> SocketAddr {
        let listener = TcpListener::bind("0.0.0.0:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || serve(&listener, crate::global(), &permits));
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn answer(mut stream: TcpStream) -> String {
        let mut text = String::new();
        let _ = stream.read_to_string(&mut text);
        text
    }

    #[test]
    fn a_client_that_trickles_its_request_does_not_block_the_next_scrape() {
        let address = start(|_| false);
        let mut slow = TcpStream::connect(address).unwrap();
        std::thread::spawn(move || {
            while slow.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        let mut scrape = TcpStream::connect(address).unwrap();
        scrape.set_read_timeout(Some(REQUEST_DEADLINE * 2)).unwrap();
        scrape.write_all(REQUEST).unwrap();
        assert!(answer(scrape).starts_with("HTTP/1.1 200 OK"));
        assert!(started.elapsed() < REQUEST_DEADLINE * 2);
    }

    #[test]
    fn only_loopback_and_permitted_peers_are_served() {
        let Ok(probe) = std::net::UdpSocket::bind("0.0.0.0:0") else {
            return;
        };
        if probe.connect("192.0.2.1:9").is_err() {
            return;
        }
        let own = probe.local_addr().unwrap().ip();
        for (permitted, expected) in [(false, ""), (true, "HTTP/1.1 200 OK")] {
            let address = start(move |peer| permitted && peer == own);
            let mut remote = TcpStream::connect((own, address.port())).unwrap();
            let _ = remote.write_all(REQUEST);
            let text = answer(remote);
            assert_eq!(text.get(..expected.len()), Some(expected));
            assert_eq!(text.is_empty(), !permitted);
            let mut local = TcpStream::connect(address).unwrap();
            local.write_all(REQUEST).unwrap();
            assert!(answer(local).starts_with("HTTP/1.1 200 OK"));
        }
    }
}
