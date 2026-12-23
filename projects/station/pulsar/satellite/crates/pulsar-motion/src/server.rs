use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};

use pulsar_core::net::accept_exhausted;
use socket2::{SockRef, TcpKeepalive};
use tracing::{info, warn};

use crate::access::SharedAccess;
use crate::hub::Hub;
use crate::tap::{MotionTap, Shared};
use crate::wire::Layout;
use crate::{PATH, priority, wire};

const REQUEST_LIMIT: usize = 2048;
const HEAD_DEADLINE: Duration = Duration::from_secs(3);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
const ACCEPT_RETRY: Duration = Duration::from_millis(500);
pub const MAX_CONNECTIONS: usize = 8;

pub fn spawn(port: u16, access: SharedAccess) -> io::Result<MotionTap> {
    let tap = serve_on(TcpListener::bind(("0.0.0.0", port))?, access)?;
    info!("motion: listening on :{port}{PATH}");
    Ok(tap)
}

pub fn serve_on(listener: TcpListener, access: SharedAccess) -> io::Result<MotionTap> {
    let (shared, rx) = Shared::new();
    let hub = Hub::new(Arc::clone(&shared));
    thread::Builder::new()
        .name("pulsar-motion".into())
        .spawn(move || {
            if !priority::lower_current_thread() {
                warn!("motion: analysis thread keeps normal priority");
            }
            hub.run(&rx);
        })?;
    let accept = Arc::clone(&shared);
    thread::Builder::new()
        .name("motion-accept".into())
        .spawn(move || serve(listener.incoming(), &accept, &access))?;
    Ok(MotionTap::new(shared))
}

struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(open: &Arc<AtomicUsize>) -> Option<Self> {
        open.try_update(Relaxed, Relaxed, |n| (n < MAX_CONNECTIONS).then_some(n + 1))
            .ok()
            .map(|_| Self(Arc::clone(open)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

fn serve(
    incoming: impl Iterator<Item = io::Result<TcpStream>>,
    shared: &Arc<Shared>,
    access: &SharedAccess,
) {
    let open = Arc::new(AtomicUsize::new(0));
    let mut failing = false;
    for stream in incoming {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) if accept_exhausted(&e) => {
                if !failing {
                    warn!("motion: accept: {e}");
                }
                failing = true;
                thread::sleep(ACCEPT_RETRY);
                continue;
            }
            Err(_) => continue,
        };
        failing = false;
        let admitted = stream
            .peer_addr()
            .is_ok_and(|peer| access.permits(peer.ip()));
        let Some(slot) = admitted.then(|| Slot::take(&open)).flatten() else {
            continue;
        };
        let shared = Arc::clone(shared);
        let started = thread::Builder::new()
            .name("motion-client".into())
            .spawn(move || client(stream, &shared, slot));
        if let Err(e) = started {
            warn!("motion: client thread: {e}");
        }
    }
}

fn configure(stream: &TcpStream) {
    let socket = SockRef::from(stream);
    let _ = socket.set_tcp_nodelay(true);
    let keepalive = TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(3))
        .with_retries(3);
    let _ = socket.set_tcp_keepalive(&keepalive);
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
}

fn client(mut stream: TcpStream, shared: &Shared, _slot: Slot) {
    configure(&stream);
    let Some(head) = read_head(&mut stream, Instant::now() + HEAD_DEADLINE) else {
        return;
    };
    let Some(layout) = motion_layout(&head) else {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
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
    let mut bytes = Vec::with_capacity(wire::MAX_PACKET);
    while let Ok(datagram) = rx.recv() {
        datagram.write(layout, &mut bytes);
        if stream.write_all(&bytes).is_err() {
            break;
        }
    }
    info!("motion: listener left");
}

fn read_head(stream: &mut TcpStream, deadline: Instant) -> Option<String> {
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 256];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let n = stream.read(&mut byte).ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&byte[..n]);
        if buf.len() > REQUEST_LIMIT {
            return None;
        }
    }
    String::from_utf8(buf).ok()
}

pub fn motion_layout(head: &str) -> Option<Layout> {
    let mut parts = head.lines().next().unwrap_or("").split(' ');
    let method = parts.next();
    let target = parts.next().unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    (method == Some("GET") && path == PATH).then(|| Layout::from_query(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wants_motion(head: &str) -> bool {
        motion_layout(head).is_some()
    }

    #[test]
    fn routes_only_motion_get() {
        assert!(wants_motion("GET /v1/motion HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(wants_motion("GET /v1/motion?x=1 HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion("POST /v1/motion HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion("GET /v1/motions HTTP/1.1\r\n\r\n"));
        assert!(!wants_motion(""));
        assert_eq!(
            motion_layout("GET /v1/motion HTTP/1.1\r\n\r\n"),
            Some(Layout::Controls)
        );
        assert_eq!(
            motion_layout("GET /v1/motion?bands=64 HTTP/1.1\r\n\r\n"),
            Some(Layout::Spectrum)
        );
    }

    #[test]
    fn accept_waits_when_descriptors_run_out() {
        let (shared, _rx) = Shared::new();
        let access = SharedAccess::new(crate::access::Access::parse(None));
        let elapsed = |code: i32| {
            let started = Instant::now();
            serve(
                std::iter::once(Err(io::Error::from_raw_os_error(code))),
                &shared,
                &access,
            );
            started.elapsed()
        };
        assert!(elapsed(libc::EMFILE) >= ACCEPT_RETRY);
        assert!(elapsed(libc::ECONNABORTED) < ACCEPT_RETRY);
    }

    #[test]
    fn connection_slots_are_bounded_and_returned() {
        let open = Arc::new(AtomicUsize::new(0));
        let slots: Vec<Slot> = (0..MAX_CONNECTIONS)
            .filter_map(|_| Slot::take(&open))
            .collect();
        assert_eq!(slots.len(), MAX_CONNECTIONS);
        assert!(Slot::take(&open).is_none());
        drop(slots);
        assert_eq!(open.load(Relaxed), 0);
    }
}
