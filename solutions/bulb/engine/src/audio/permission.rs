use super::AudioSource;
use crate::feed::Input;
use std::time::{Duration, Instant};

pub const RECHECK: Duration = Duration::from_secs(10);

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

    pub fn drain_at(&mut self, now: Instant, out: &mut Vec<Input>) {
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
