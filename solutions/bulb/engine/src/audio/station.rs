use super::AudioSource;
use crate::feed::{CONTROLS, Input, dequantize};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAGIC: [u8; 2] = *b"BM";
pub const VERSION: u8 = 1;
pub const HEADER: usize = 11;
pub const MAX_FRAMES: usize = 25;
pub const CONTENT_TYPE: &str = "application/x-bulb-motion";
pub const DIRECT_PATH: &str = "/v1/motion";
pub const RELAY_PATH: &str = "/v1/player/motion";
pub const STALL: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Frames,
    Stop,
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: Kind,
    pub epoch: u16,
    pub seq: u32,
    pub frames: Vec<[u8; CONTROLS]>,
}

pub enum Decoded {
    Packet(Packet, usize),
    Need,
    Invalid,
}

#[must_use]
pub fn decode(bytes: &[u8]) -> Decoded {
    let Some(head) = bytes.get(..HEADER) else {
        return Decoded::Need;
    };
    if head[..2] != MAGIC || head[2] != VERSION {
        return Decoded::Invalid;
    }
    let kind = match head[3] {
        0 => Kind::Frames,
        1 => Kind::Stop,
        2 => Kind::Idle,
        _ => return Decoded::Invalid,
    };
    let count = usize::from(head[10]);
    if count > MAX_FRAMES {
        return Decoded::Invalid;
    }
    let size = HEADER + count * CONTROLS;
    let Some(body) = bytes.get(HEADER..size) else {
        return Decoded::Need;
    };
    let frames = body.as_chunks::<CONTROLS>().0.to_vec();
    Decoded::Packet(
        Packet {
            kind,
            epoch: u16::from_le_bytes([head[4], head[5]]),
            seq: u32::from_le_bytes([head[6], head[7], head[8], head[9]]),
            frames,
        },
        size,
    )
}

#[derive(Default)]
pub struct Session {
    buffer: Vec<u8>,
    epoch: Option<u16>,
}

impl Session {
    pub fn feed(&mut self, chunk: &[u8], out: &mut Vec<Input>) -> Result<(), &'static str> {
        self.buffer.extend_from_slice(chunk);
        let mut used = 0;
        loop {
            match decode(&self.buffer[used..]) {
                Decoded::Need => break,
                Decoded::Invalid => return Err("invalid motion packet"),
                Decoded::Packet(p, size) => {
                    used += size;
                    if self.epoch != Some(p.epoch) {
                        if self.epoch.is_some() {
                            out.push(Input::Reset);
                        }
                        self.epoch = Some(p.epoch);
                    }
                    match p.kind {
                        Kind::Frames => {
                            out.extend(p.frames.iter().map(|f| Input::Features(dequantize(f))));
                        }
                        Kind::Stop => {
                            out.push(Input::Reset);
                            self.epoch = None;
                        }
                        Kind::Idle => {}
                    }
                }
            }
        }
        self.buffer.drain(..used);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub url: String,
    pub token: Option<String>,
}

#[must_use]
pub fn target(station: &str, server: &str, token: &str) -> Option<Target> {
    let station = station.trim();
    let token = (!token.trim().is_empty()).then(|| token.trim().to_owned());
    if station.is_empty() {
        let base = server.trim().trim_end_matches('/');
        return base.starts_with("https://").then(|| Target {
            url: format!("{base}{RELAY_PATH}"),
            token,
        });
    }
    if station.starts_with("https://") {
        let base = station.trim_end_matches('/');
        let url = if base.ends_with(RELAY_PATH) || base.ends_with(DIRECT_PATH) {
            base.to_owned()
        } else {
            format!("{base}{RELAY_PATH}")
        };
        return Some(Target { url, token });
    }
    let base = station
        .strip_prefix("http://")
        .unwrap_or(station)
        .trim_end_matches('/');
    let host = base.split('/').next().unwrap_or(base);
    if host.is_empty() {
        return None;
    }
    let host = if host.contains(':') && !host.ends_with(']') {
        host.to_owned()
    } else {
        format!("{host}:8929")
    };
    Some(Target {
        url: format!("http://{host}{DIRECT_PATH}"),
        token: None,
    })
}

pub struct StationSource {
    rx: Receiver<Input>,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<String>>,
    label: String,
}

impl StationSource {
    #[must_use]
    pub fn spawn(target: Target) -> Self {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new("connecting".to_owned()));
        let label = target.url.clone();
        let (s, st) = (stop.clone(), state.clone());
        std::thread::Builder::new()
            .name("bulb-station".into())
            .spawn(move || run(&target, &tx, &s, &st))
            .ok();
        Self {
            rx,
            stop,
            state,
            label,
        }
    }
}

impl Drop for StationSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl AudioSource for StationSource {
    fn name(&self) -> &'static str {
        "station"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        out.extend(self.rx.try_iter());
    }

    fn status(&self) -> String {
        let state = self.state.lock().map(|s| s.clone()).unwrap_or_default();
        format!("station {} ({state})", self.label)
    }
}

fn set(state: &Mutex<String>, text: impl Into<String>) {
    if let Ok(mut s) = state.lock() {
        *s = text.into();
    }
}

fn run(target: &Target, tx: &Sender<Input>, stop: &AtomicBool, state: &Mutex<String>) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_recv_response(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(STALL))
        .http_status_as_error(true)
        .build()
        .into();
    while !stop.load(Ordering::Relaxed) {
        let result = stream(&agent, target, tx, stop, state);
        if tx.send(Input::Reset).is_err() {
            return;
        }
        set(state, result.err().unwrap_or_else(|| "closed".into()));
        let mut waited = Duration::ZERO;
        while waited < RETRY && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            waited += Duration::from_millis(100);
        }
    }
}

fn stream(
    agent: &ureq::Agent,
    target: &Target,
    tx: &Sender<Input>,
    stop: &AtomicBool,
    state: &Mutex<String>,
) -> Result<(), String> {
    let mut request = agent.get(&target.url).header("accept", CONTENT_TYPE);
    if let Some(token) = &target.token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = request.call().map_err(|e| e.to_string())?;
    set(state, "streaming");
    let mut reader = response.into_body().into_reader();
    let mut session = Session::default();
    let mut chunk = [0u8; 4096];
    let mut out = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let n = reader.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        session.feed(&chunk[..n], &mut out)?;
        for input in out.drain(..) {
            tx.send(input).map_err(|_| "closed".to_owned())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(kind: u8, epoch: u16, frames: &[[u8; CONTROLS]]) -> Vec<u8> {
        let mut b = vec![b'B', b'M', 1, kind];
        b.extend_from_slice(&epoch.to_le_bytes());
        b.extend_from_slice(&7u32.to_le_bytes());
        b.push(frames.len() as u8);
        for f in frames {
            b.extend_from_slice(f);
        }
        b
    }

    #[test]
    fn decodes_split_packets_and_epochs() {
        let mut s = Session::default();
        let mut out = Vec::new();
        let mut bytes = packet(0, 1, &[[255; CONTROLS], [0; CONTROLS]]);
        bytes.extend(packet(2, 1, &[]));
        bytes.extend(packet(0, 2, &[[51; CONTROLS]]));
        bytes.extend(packet(1, 2, &[]));
        let (a, b) = bytes.split_at(17);
        s.feed(a, &mut out).unwrap();
        assert!(out.is_empty());
        s.feed(b, &mut out).unwrap();
        assert_eq!(out.len(), 5);
        assert_eq!(out[0], Input::Features([1.; CONTROLS]));
        assert_eq!(out[2], Input::Reset);
        assert_eq!(out[3], Input::Features([0.2; CONTROLS]));
        assert_eq!(out[4], Input::Reset);
        assert!(
            s.feed(b"XX\x01\x00\x00\x00\x00\x00\x00\x00\x00", &mut out)
                .is_err()
        );
    }

    #[test]
    fn decode_rejects_oversized_counts() {
        let mut b = packet(0, 1, &[]);
        b[10] = 26;
        assert!(matches!(decode(&b), Decoded::Invalid));
        assert!(matches!(decode(&b[..5]), Decoded::Need));
    }

    #[test]
    fn targets_follow_android_paths() {
        assert_eq!(
            target("", "https://control.example/", "t"),
            Some(Target {
                url: "https://control.example/v1/player/motion".into(),
                token: Some("t".into())
            })
        );
        assert_eq!(target("", "http://x", "t"), None);
        assert_eq!(
            target("192.0.2.7", "", "t"),
            Some(Target {
                url: "http://192.0.2.7:8929/v1/motion".into(),
                token: None
            })
        );
        assert_eq!(
            target("http://192.0.2.7:9000/", "", "").unwrap().url,
            "http://192.0.2.7:9000/v1/motion"
        );
        assert_eq!(
            target("https://relay.example", "", "").unwrap().url,
            "https://relay.example/v1/player/motion"
        );
    }

    #[test]
    fn streams_from_a_local_station() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            use std::io::Write;
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = [0u8; 512];
            let _ = sock.read(&mut req);
            let mut body =
                b"HTTP/1.1 200 OK\r\ncontent-type: application/x-bulb-motion\r\n\r\n".to_vec();
            body.extend(packet(0, 3, &[[128; CONTROLS]; 5]));
            sock.write_all(&body).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let mut src = StationSource::spawn(target(&addr.to_string(), "", "").unwrap());
        let mut got = Vec::new();
        for _ in 0..50 {
            src.drain(&mut got);
            if got
                .iter()
                .filter(|i| matches!(i, Input::Features(_)))
                .count()
                >= 5
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            got.iter()
                .filter(|i| matches!(i, Input::Features(_)))
                .count(),
            5
        );
        assert!(src.status().contains("station"));
    }
}
