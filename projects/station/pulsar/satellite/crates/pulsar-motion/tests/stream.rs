use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use pulsar_motion::{Access, SharedAccess};

use pulsar_motion::wire::{HEADER, Kind, Packet};

fn connect(port: u16, path: &str) -> TcpStream {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: station\r\n\r\n").unwrap();
    s
}

fn head(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).unwrap() == 0 {
            break;
        }
        buf.push(b[0]);
    }
    String::from_utf8(buf).unwrap()
}

fn packet(s: &mut TcpStream) -> Packet {
    let mut header = [0u8; HEADER];
    s.read_exact(&mut header).unwrap();
    let mut body = vec![0u8; usize::from(header[HEADER - 1]) * 10];
    s.read_exact(&mut body).unwrap();
    let mut all = header.to_vec();
    all.extend_from_slice(&body);
    Packet::decode(&all).expect("packet").0
}

fn feed_paced(tap: &pulsar_motion::MotionTap, periods: usize) {
    let period = vec![0u8; 4_800 * 4];
    for _ in 0..periods {
        tap.feed(&period, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn streams_frames_to_a_listener_then_stop() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tap = pulsar_motion::serve_on(listener, SharedAccess::default()).unwrap();

    let mut missing = connect(port, "/v1/other");
    assert!(head(&mut missing).starts_with("HTTP/1.1 404"));

    let mut s = connect(port, "/v1/motion");
    let h = head(&mut s);
    assert!(h.starts_with("HTTP/1.1 200"), "{h}");
    assert!(h.contains("application/x-bulb-motion"));

    let deadline = Instant::now() + Duration::from_secs(5);
    while !tap.listening() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    tap.configure(48_000, 2, 16);
    feed_paced(&tap, 20);

    let mut frames = 0;
    let mut seq = None;
    while frames < 150 {
        let p = packet(&mut s);
        if p.kind != Kind::Frames {
            continue;
        }
        assert_eq!(p.frames.len(), 5);
        if let Some(prev) = seq {
            assert_eq!(p.seq, prev + 5);
        }
        seq = Some(p.seq);
        frames += p.frames.len();
    }
    tap.stop();
    let mut kind = packet(&mut s).kind;
    while kind != Kind::Stop {
        kind = packet(&mut s).kind;
    }
}

#[test]
fn frames_wait_for_the_sink_delay() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tap = pulsar_motion::serve_on(listener, SharedAccess::default()).unwrap();
    let mut s = connect(port, "/v1/motion");
    assert!(head(&mut s).starts_with("HTTP/1.1 200"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !tap.listening() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    tap.configure(48_000, 2, 16);
    let fed = Instant::now();
    tap.feed(&vec![0u8; 4_800 * 4], Duration::from_millis(400));
    while packet(&mut s).kind != Kind::Frames {}
    assert!(
        fed.elapsed() >= Duration::from_millis(390),
        "{:?}",
        fed.elapsed()
    );
}

#[test]
fn refuses_peers_outside_the_allow_list() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let only = SharedAccess::new(Access::parse(Some("192.0.2.27")));
    let _tap = pulsar_motion::serve_on(listener, only).unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut b = [0u8; 1];
    assert!(matches!(s.read(&mut b), Ok(0) | Err(_)));
}
