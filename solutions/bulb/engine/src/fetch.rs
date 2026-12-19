use crate::config::Config;
use crate::hud::data::Snapshot;
use crate::hud::format::{Link, POLL_SECS};
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const TIMEOUT: Duration = Duration::from_secs(8);
pub const PATH: &str = "/v1/system/hud";

#[must_use]
pub fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64())
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn point(place: &str) -> Option<(String, String)> {
    let (a, b) = place.split_once([',', ';'])?;
    let (a, b) = (a.trim(), b.trim());
    let ok = |s: &str, int: usize| {
        let s = s.strip_prefix('-').unwrap_or(s);
        let (i, f) = s.split_once('.').unwrap_or((s, ""));
        (1..=int).contains(&i.len())
            && i.bytes().all(|c| c.is_ascii_digit())
            && (f.is_empty() && !s.ends_with('.')
                || f.bytes().all(|c| c.is_ascii_digit()) && !f.is_empty())
    };
    (ok(a, 2) && ok(b, 3)).then(|| (a.to_owned(), b.to_owned()))
}

#[must_use]
pub fn needs_location(config: &Config) -> bool {
    config.weather.enabled && config.weather.place.trim().is_empty()
}

#[must_use]
pub fn query_at(config: &Config, auto: Option<crate::geo::Point>) -> String {
    match auto {
        Some(p) if needs_location(config) => p.query(),
        _ => query(config),
    }
}

#[must_use]
pub fn query(config: &Config) -> String {
    let place = config.weather.place.trim();
    if !config.weather.enabled || place.is_empty() {
        return String::new();
    }
    point(place).map_or_else(
        || format!("?city={}", encode(place)),
        |(lat, lon)| format!("?lat={}&lon={}", encode(&lat), encode(&lon)),
    )
}

fn loopback(host: &str) -> bool {
    let host = host.split(':').next().unwrap_or(host);
    matches!(host, "127.0.0.1" | "localhost" | "[")
}

#[must_use]
pub fn endpoint(config: &Config) -> Option<String> {
    endpoint_at(config, None)
}

#[must_use]
pub fn located_endpoint(config: &Config) -> Option<String> {
    let base = endpoint(config)?;
    if !needs_location(config) || !wanted(config) {
        return Some(base);
    }
    endpoint_at(config, crate::geo::locate(unix_now()))
}

#[must_use]
pub fn endpoint_at(config: &Config, auto: Option<crate::geo::Point>) -> Option<String> {
    let base = config.server.url.trim().trim_end_matches('/');
    let secure = base.strip_prefix("https://").is_some_and(|rest| {
        !rest.is_empty() && !rest.contains(char::is_whitespace) && !rest.starts_with('/')
    });
    let local = base.strip_prefix("http://").is_some_and(loopback);
    (secure || local).then(|| format!("{base}{PATH}{}", query_at(config, auto)))
}

#[must_use]
pub fn wanted(config: &Config) -> bool {
    config.hud.enabled || config.clock.enabled && config.weather.enabled
}

pub fn fetch_once(agent: &ureq::Agent, url: &str, token: &str) -> anyhow::Result<Snapshot> {
    let response = agent
        .get(url)
        .header("authorization", format!("Bearer {token}"))
        .header("cache-control", "no-store")
        .call()?;
    let bytes = response
        .into_body()
        .with_config()
        .limit(1 << 20)
        .read_to_vec()?;
    Snapshot::parse(&bytes)
}

#[must_use]
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(true)
        .build()
        .into()
}

#[derive(Clone)]
pub struct Shared {
    link: Arc<Mutex<Link>>,
    generation: Arc<AtomicU64>,
}

impl Shared {
    #[must_use]
    pub fn new(configured: bool) -> Self {
        Self {
            link: Arc::new(Mutex::new(Link {
                configured,
                ..Link::default()
            })),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    #[must_use]
    pub fn link(&self) -> Link {
        self.link.lock().map(|l| l.clone()).unwrap_or_default()
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn record(&self, result: anyhow::Result<Snapshot>, at: f64) {
        if let Ok(mut link) = self.link.lock() {
            match result {
                Ok(data) => {
                    link.data = Some(data);
                    link.ok_at = Some(at);
                    link.failed = false;
                }
                Err(_) => link.failed = true,
            }
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

pub struct Poller {
    pub shared: Shared,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

impl Poller {
    #[must_use]
    pub fn start(config: &Config) -> Self {
        let url = endpoint(config);
        let token = config.token().to_owned();
        let configured = url.is_some() && !token.is_empty();
        let shared = Shared::new(configured);
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        if configured && wanted(config) {
            let (s, st, p) = (shared.clone(), stop.clone(), paused.clone());
            let config = config.clone();
            std::thread::Builder::new()
                .name("bulb-hud".into())
                .spawn(move || {
                    let url = located_endpoint(&config).unwrap_or_default();
                    let agent = agent();
                    while !st.load(Ordering::Relaxed) {
                        if !p.load(Ordering::Relaxed) {
                            s.record(fetch_once(&agent, &url, &token), unix_now());
                        }
                        for _ in 0..POLL_SECS * 10 {
                            if st.load(Ordering::Relaxed) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                })
                .ok();
        }
        Self {
            shared,
            stop,
            paused,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(url: &str, place: &str) -> Config {
        let mut c = Config::default();
        c.server.url = url.into();
        c.weather.place = place.into();
        c
    }

    #[test]
    fn endpoint_and_query_match_hud_js() {
        assert_eq!(
            endpoint(&config("https://control.example/", "")).unwrap(),
            "https://control.example/v1/system/hud"
        );
        assert_eq!(
            endpoint(&config("https://control.example", "Testgrad")).unwrap(),
            "https://control.example/v1/system/hud?city=Testgrad"
        );
        assert_eq!(
            endpoint(&config("https://c.example", " 51.1, 71.4 ")).unwrap(),
            "https://c.example/v1/system/hud?lat=51.1&lon=71.4"
        );
        assert_eq!(
            endpoint(&config("https://c.example", "Нур-Султан")).unwrap(),
            "https://c.example/v1/system/hud?city=%D0%9D%D1%83%D1%80-%D0%A1%D1%83%D0%BB%D1%82%D0%B0%D0%BD"
        );
        assert_eq!(
            endpoint(&config("https://c.example", "123, 4")).unwrap(),
            "https://c.example/v1/system/hud?city=123%2C%204"
        );
        let auto = crate::geo::Point::new(44.853, 65.509);
        assert_eq!(
            endpoint_at(&config("https://c.example", "123, 4"), auto).unwrap(),
            "https://c.example/v1/system/hud?city=123%2C%204"
        );
        assert_eq!(
            endpoint_at(&config("https://c.example", " "), auto).unwrap(),
            "https://c.example/v1/system/hud?lat=44.85&lon=65.51"
        );
        assert!(endpoint(&config("http://control.example", "")).is_none());
        assert!(endpoint(&config("ftp://x", "")).is_none());
        assert!(endpoint(&config("http://127.0.0.1:9", "")).is_some());
        let mut c = config("https://c.example", "Testgrad");
        c.weather.enabled = false;
        assert_eq!(endpoint(&c).unwrap(), "https://c.example/v1/system/hud");
    }

    #[test]
    fn fetches_with_bearer_and_records_link_state() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = vec![0u8; 2048];
            let n = sock.read(&mut req).unwrap();
            let req = String::from_utf8_lossy(&req[..n]).to_string();
            let body = include_str!("../../tests/fixtures/hud-healthy.json");
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).unwrap();
            req
        });
        let c = config(&format!("http://{addr}"), "");
        let url = endpoint(&c).unwrap();
        let shared = Shared::new(true);
        shared.record(fetch_once(&agent(), &url, "secret"), 5.);
        let req = server.join().unwrap();
        assert!(req.starts_with("GET /v1/system/hud HTTP/1.1"));
        assert!(
            req.to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
        let link = shared.link();
        assert_eq!(link.ok_at, Some(5.));
        assert!(!link.failed);
        assert_eq!(shared.generation(), 1);
        shared.record(Err(anyhow::anyhow!("x")), 6.);
        let link = shared.link();
        assert!(link.failed && link.data.is_some());
    }
}
