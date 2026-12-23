use super::AudioSource;
use crate::feed::Input;
use std::time::{Duration, Instant};

pub const RECHECK: Duration = Duration::from_secs(10);
pub const REQUEST_MARKER: &str = "screen-capture-requested";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Never,
    OncePerBinary,
    Always,
}

#[must_use]
pub fn should_request(ask: Ask, granted: bool, marker: Option<&str>, binary: &str) -> bool {
    if granted {
        return false;
    }
    match ask {
        Ask::Never => false,
        Ask::Always => true,
        Ask::OncePerBinary => marker.map(str::trim) != Some(binary),
    }
}

#[must_use]
pub fn binary_fingerprint() -> Option<String> {
    use sha2::{Digest, Sha256};
    let exe = std::env::current_exe().ok()?;
    let bytes = std::fs::read(exe).ok()?;
    Some(hex::encode(Sha256::digest(bytes)))
}

#[must_use]
pub fn marker_path() -> Option<std::path::PathBuf> {
    crate::config::app_dir().map(|d| d.join(REQUEST_MARKER))
}

pub fn request_if_needed(ask: Ask, granted: bool, request: impl FnOnce()) {
    let binary = binary_fingerprint().unwrap_or_default();
    let path = marker_path();
    let marker = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
    if !should_request(ask, granted, marker.as_deref(), &binary) {
        return;
    }
    request();
    if let Some(p) = path {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        if let Err(e) = std::fs::write(&p, &binary) {
            crate::logfile::error(&format!("permission marker {}: {e}", p.display()));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Pending,
    Granted,
    Denied {
        domain: String,
        code: isize,
        message: String,
    },
}

impl Probe {
    #[must_use]
    pub const fn granted(&self) -> bool {
        matches!(self, Self::Granted)
    }

    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Pending => "screen capture probe pending".into(),
            Self::Granted => "ScreenCaptureKit shareable content available".into(),
            Self::Denied {
                domain,
                code,
                message,
            } => format!("ScreenCaptureKit refused shareable content: {domain} {code}: {message}"),
        }
    }
}

#[derive(Default)]
pub struct ChangeLog {
    last: Option<Probe>,
}

impl ChangeLog {
    pub fn note(&mut self, probe: &Probe) -> Option<String> {
        if matches!(probe, Probe::Pending) || self.last.as_ref() == Some(probe) {
            return None;
        }
        self.last = Some(probe.clone());
        Some(probe.describe())
    }
}

type Spawn = Box<dyn FnMut() -> Result<Box<dyn AudioSource>, String> + Send>;

pub struct AwaitPermission {
    granted: Box<dyn FnMut() -> bool + Send>,
    spawn: Spawn,
    every: Duration,
    checked: Option<Instant>,
    inner: Option<Box<dyn AudioSource>>,
    waiting: String,
}

impl AwaitPermission {
    #[must_use]
    pub fn new(
        granted: impl FnMut() -> bool + Send + 'static,
        spawn: impl FnMut() -> Result<Box<dyn AudioSource>, String> + Send + 'static,
        every: Duration,
        waiting: impl Into<String>,
    ) -> Self {
        Self {
            granted: Box::new(granted),
            spawn: Box::new(spawn),
            every,
            checked: None,
            inner: None,
            waiting: waiting.into(),
        }
    }

    #[must_use]
    pub const fn ready(&self) -> bool {
        self.inner.is_some()
    }

    fn drop_dead(&mut self, now: Instant) {
        if let Some(dead) = self.inner.take_if(|s| !s.alive()) {
            self.waiting = dead.status();
            crate::logfile::info(&format!("{}; starting capture again", self.waiting));
            self.checked = Some(now);
        }
    }

    pub fn drain_at(&mut self, now: Instant, out: &mut Vec<Input>) {
        self.drop_dead(now);
        if self.inner.is_none()
            && self
                .checked
                .is_none_or(|t| now.duration_since(t) >= self.every)
        {
            self.checked = Some(now);
            if (self.granted)() {
                match (self.spawn)() {
                    Ok(source) => {
                        crate::logfile::info("system audio permission granted; starting capture");
                        self.inner = Some(source);
                    }
                    Err(e) => self.waiting = e,
                }
            }
        }
        if let Some(inner) = self.inner.as_mut() {
            inner.drain(out);
        }
    }
}

impl AudioSource for AwaitPermission {
    fn name(&self) -> &str {
        self.inner
            .as_ref()
            .map_or("awaiting-permission", |s| s.name())
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        self.drain_at(Instant::now(), out);
    }

    fn status(&self) -> String {
        self.inner
            .as_ref()
            .map_or_else(|| self.waiting.clone(), |s| s.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Scripted;
    use crate::feed::CONTROLS;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    fn denied(code: isize) -> Probe {
        Probe::Denied {
            domain: "com.apple.ScreenCaptureKit.SCStreamErrorDomain".into(),
            code,
            message: "declined".into(),
        }
    }

    #[test]
    fn probe_is_granted_only_on_shareable_content() {
        assert!(Probe::Granted.granted());
        assert!(!Probe::Pending.granted());
        assert!(!denied(-3801).granted());
        assert_eq!(
            denied(-3801).describe(),
            "ScreenCaptureKit refused shareable content: com.apple.ScreenCaptureKit.SCStreamErrorDomain -3801: declined"
        );
    }

    #[test]
    fn change_log_reports_each_distinct_result_once() {
        let mut log = ChangeLog::default();
        assert_eq!(log.note(&Probe::Pending), None);
        assert!(log.note(&denied(-3801)).is_some());
        assert_eq!(log.note(&denied(-3801)), None);
        assert_eq!(log.note(&Probe::Pending), None);
        assert!(log.note(&denied(-3802)).is_some());
        assert!(log.note(&Probe::Granted).is_some());
        assert_eq!(log.note(&Probe::Granted), None);
        assert!(log.note(&denied(-3801)).is_some());
    }

    #[test]
    fn permission_is_requested_once_per_binary() {
        assert!(should_request(Ask::OncePerBinary, false, None, "abc"));
        assert!(!should_request(
            Ask::OncePerBinary,
            false,
            Some("abc\n"),
            "abc"
        ));
        assert!(should_request(
            Ask::OncePerBinary,
            false,
            Some("old"),
            "abc"
        ));
        assert!(!should_request(Ask::OncePerBinary, true, None, "abc"));
        assert!(!should_request(Ask::Never, false, None, "abc"));
        assert!(should_request(Ask::Always, false, Some("abc"), "abc"));
        assert!(!should_request(Ask::Always, true, None, "abc"));
    }

    #[test]
    fn starts_the_source_once_permission_appears() {
        let allowed = Arc::new(AtomicBool::new(false));
        let checks = Arc::new(AtomicU32::new(0));
        let spawns = Arc::new(AtomicU32::new(0));
        let (a, c, s) = (allowed.clone(), checks.clone(), spawns.clone());
        let mut source = AwaitPermission::new(
            move || {
                c.fetch_add(1, Ordering::SeqCst);
                a.load(Ordering::SeqCst)
            },
            move || {
                s.fetch_add(1, Ordering::SeqCst);
                Ok(
                    Box::new(Scripted::new(vec![Input::Features([0.5; CONTROLS])]))
                        as Box<dyn AudioSource>,
                )
            },
            Duration::from_secs(10),
            "needs permission",
        );
        let t0 = Instant::now();
        let mut out = Vec::new();
        source.drain_at(t0, &mut out);
        source.drain_at(t0 + Duration::from_secs(5), &mut out);
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        assert!(out.is_empty());
        assert_eq!(source.status(), "needs permission");
        assert_eq!(source.name(), "awaiting-permission");

        allowed.store(true, Ordering::SeqCst);
        source.drain_at(t0 + Duration::from_secs(9), &mut out);
        assert!(!source.ready());
        source.drain_at(t0 + Duration::from_secs(10), &mut out);
        assert!(source.ready());
        assert_eq!(out, vec![Input::Features([0.5; CONTROLS])]);
        assert_eq!(source.name(), "scripted");

        source.drain_at(t0 + Duration::from_secs(30), &mut out);
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        assert_eq!(spawns.load(Ordering::SeqCst), 1);
    }

    struct Mortal(Arc<AtomicBool>);

    impl AudioSource for Mortal {
        fn name(&self) -> &'static str {
            "mortal"
        }

        fn drain(&mut self, out: &mut Vec<Input>) {
            out.push(Input::Level(-20.));
        }

        fn status(&self) -> String {
            "display went away".into()
        }

        fn alive(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn a_dead_source_is_replaced_after_the_recheck_interval() {
        let alive = Arc::new(AtomicBool::new(true));
        let spawns = Arc::new(AtomicU32::new(0));
        let (a, s) = (alive.clone(), spawns.clone());
        let mut source = AwaitPermission::new(
            || true,
            move || {
                s.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Mortal(a.clone())) as Box<dyn AudioSource>)
            },
            Duration::from_secs(10),
            "needs permission",
        );
        let t0 = Instant::now();
        let mut out = Vec::new();
        source.drain_at(t0, &mut out);
        source.drain_at(t0 + Duration::from_secs(60), &mut out);
        assert_eq!((spawns.load(Ordering::SeqCst), out.len()), (1, 2));

        alive.store(false, Ordering::SeqCst);
        source.drain_at(t0 + Duration::from_secs(61), &mut out);
        assert!(!source.ready());
        assert_eq!(source.status(), "display went away");
        alive.store(true, Ordering::SeqCst);
        source.drain_at(t0 + Duration::from_secs(70), &mut out);
        assert_eq!((spawns.load(Ordering::SeqCst), out.len()), (1, 2));
        source.drain_at(t0 + Duration::from_secs(71), &mut out);
        assert_eq!((spawns.load(Ordering::SeqCst), out.len()), (2, 3));
        assert_eq!(source.name(), "mortal");
    }

    #[test]
    fn spawn_failure_keeps_waiting_and_reports_why() {
        let mut source = AwaitPermission::new(
            || true,
            || Err("no display".into()),
            Duration::from_secs(10),
            "needs permission",
        );
        let t0 = Instant::now();
        let mut out = Vec::new();
        source.drain_at(t0, &mut out);
        assert!(!source.ready());
        assert_eq!(source.status(), "no display");
    }
}
