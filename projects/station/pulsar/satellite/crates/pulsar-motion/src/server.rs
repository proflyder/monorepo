use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tracing::{info, warn};

use crate::hub::Hub;
use crate::tap::{MotionTap, Shared};
use crate::{PATH, wire};

const REQUEST_LIMIT: usize = 2048;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(3);

pub fn spawn(port: u16) -> io::Result<MotionTap> {
    let tap = serve_on(TcpListener::bind(("0.0.0.0", port))?)?;
    info!("motion: listening on :{port}{PATH}");
    Ok(tap)
}

pub fn serve_on(listener: TcpListener) -> io::Result<MotionTap> {
    let (shared, rx) = Shared::new();
    let hub = Hub::new(Arc::clone(&shared));
    thread::Builder::new()
        .name("pulsar-motion".into())
        .spawn(move || hub.run(&rx))?;
    let accept = Arc::clone(&shared);
    thread::Builder::new()
        .name("motion-accept".into())
        .spawn(move || serve(&listener, &accept))?;
    Ok(MotionTap::new(shared))
}

pub fn serve(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming().flatten() {
        let shared = Arc::clone(shared);
        let started = thread::Builder::new()
            .name("motion-client".into())
            .spawn(move || client(stream, &shared));
        if let Err(e) = started {
            warn!("motion: client thread: {e}");
        }
    }
}

fn client(mut stream: TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_nodelay(true);
    let Some(head) = read_head(&mut stream) else {
        return;
    };
    if !wants_motion(&head) {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let Some(rx) = shared.subscribe() else {
        let _ = stream.write_all(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    };
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        wire::CONTENT_TYPE
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    info!(
        "motion: listener joined, {} active",
        shared.listener_count()
    );
    while let Ok(bytes) = rx.recv() {
        if stream.write_all(&bytes).is_err() {
            break;
        }
    }
    info!("motion: listener left");
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 256];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut byte).ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&byte[..n]);
        if buf.len() > REQUEST_LIMIT {
            return None;
        }
    }
    String::from_utf8(buf).ok()
}

pub fn wants_motion(head: &str) -> bool {
    let mut parts = head.lines().next().unwrap_or("").split(' ');
    let method = parts.next();
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or("");
    method == Some("GET") && path == PATH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_only_motion_get() {
        assert!(wants_motion("GET /v1/motion HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(wants_motion("GET /v1/motion?x=1 HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion("POST /v1/motion HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion("GET /v1/motions HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion(""));
    }
}
