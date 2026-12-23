#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Active,
    Idle,
    Paused,
}

#[derive(Clone, Debug)]
pub struct Pacer {
    pub fps: u32,
    pub idle_fps: u32,
    pub idle_after: f64,
    paused: bool,
    occluded: bool,
    last: Option<f64>,
}

impl Pacer {
    #[must_use]
    pub fn new(fps: u32, idle_fps: u32, idle_after: f64) -> Self {
        let fps = fps.max(1);
        Self {
            fps,
            idle_fps: idle_fps.clamp(1, fps),
            idle_after,
            paused: false,
            occluded: false,
            last: None,
        }
    }

    #[must_use]
    pub const fn stopped(&self) -> bool {
        self.paused || self.occluded
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.last = None;
    }

    pub fn set_occluded(&mut self, occluded: bool) {
        self.occluded = occluded;
        self.last = None;
    }

    #[must_use]
    pub fn mode(&self, quiet_for: f64) -> Mode {
        if self.stopped() {
            Mode::Paused
        } else if quiet_for >= self.idle_after {
            Mode::Idle
        } else {
            Mode::Active
        }
    }

    #[must_use]
    pub fn interval(&self, quiet_for: f64) -> Option<f64> {
        match self.mode(quiet_for) {
            Mode::Active => Some(1. / f64::from(self.fps)),
            Mode::Idle => Some(1. / f64::from(self.idle_fps)),
            Mode::Paused => None,
        }
    }

    pub fn begin(&mut self, now: f64, quiet_for: f64) -> Option<f64> {
        let interval = self.interval(quiet_for)?;
        match self.last {
            Some(last) if now - last < interval - 0.0005 => None,
            Some(last) => {
                self.last = Some(now);
                Some((now - last).clamp(0., 0.25))
            }
            None => {
                self.last = Some(now);
                Some(0.)
            }
        }
    }

    #[must_use]
    pub fn next_wake(&self, now: f64, quiet_for: f64) -> Option<f64> {
        let interval = self.interval(quiet_for)?;
        Some(self.last.map_or(now, |last| (last + interval).max(now)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cadence {
    last: Option<f64>,
}

impl Cadence {
    #[must_use]
    pub fn due(&self, now: f64, interval: f64) -> bool {
        self.last
            .is_none_or(|last| now - last >= interval - FRAME_SLACK_SECS)
    }

    pub fn mark(&mut self, now: f64, interval: f64) {
        self.last = Some(match self.last {
            Some(last) if now - last < interval * 2. => (last + interval).max(now - interval),
            _ => now,
        });
    }

    #[must_use]
    pub fn next(&self, now: f64, interval: f64) -> f64 {
        self.last.map_or(now, |last| (last + interval).max(now))
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

pub const FRAME_SLACK_SECS: f64 = 0.002;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenFrames {
    pub frames: u32,
    pub stalls: u32,
    pub acquire_secs: f64,
    pub acquire_max: f64,
}

#[derive(Clone, Debug)]
pub struct FrameMeter {
    period: f64,
    since: Option<f64>,
    screens: Vec<ScreenFrames>,
}

pub const STALL_SECS: f64 = 0.02;

impl FrameMeter {
    #[must_use]
    pub fn new(period: f64) -> Self {
        Self {
            period,
            since: None,
            screens: Vec::new(),
        }
    }

    pub fn reset(&mut self, screens: usize, now: f64) {
        self.since = Some(now);
        self.screens = vec![ScreenFrames::default(); screens];
    }

    pub fn drawn(&mut self, screen: usize, acquire_secs: f64) {
        if let Some(s) = self.screens.get_mut(screen) {
            s.frames += 1;
            s.acquire_secs += acquire_secs;
            s.acquire_max = s.acquire_max.max(acquire_secs);
            if acquire_secs >= STALL_SECS {
                s.stalls += 1;
            }
        }
    }

    pub fn report(&mut self, now: f64) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        let span = now - since;
        if span < self.period || span <= 0. {
            return None;
        }
        if self.screens.iter().all(|s| s.frames == 0) {
            self.reset(self.screens.len(), now);
            return None;
        }
        let parts: Vec<String> = self
            .screens
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let avg = if s.frames == 0 {
                    0.
                } else {
                    s.acquire_secs / f64::from(s.frames)
                };
                format!(
                    "[{i}] {:.1} fps, acquire avg {:.1} ms max {:.1} ms, {} stalls",
                    f64::from(s.frames) / span,
                    avg * 1000.,
                    s.acquire_max * 1000.,
                    s.stalls
                )
            })
            .collect();
        self.reset(self.screens.len(), now);
        Some(format!(
            "wallpaper frames over {span:.0}s: {}",
            parts.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_to_fps_and_drops_when_idle() {
        let mut p = Pacer::new(30, 10, 5.);
        assert_eq!(p.begin(0., 0.), Some(0.));
        assert_eq!(p.begin(0.01, 0.), None);
        assert!(p.begin(1. / 30., 0.).is_some());
        let t = 1. / 30.;
        assert!((p.next_wake(t, 0.).unwrap() - 2. / 30.).abs() < 1e-9);
        assert!((p.next_wake(t, 6.).unwrap() - (t + 0.1)).abs() < 1e-9);
        assert_eq!(p.begin(t + 0.05, 6.), None);
        assert!(p.begin(t + 0.1, 6.).is_some());
        assert_eq!(p.mode(6.), Mode::Idle);
    }

    #[test]
    fn paused_or_occluded_never_draws() {
        let mut p = Pacer::new(30, 10, 5.);
        p.set_paused(true);
        assert_eq!(p.begin(1., 0.), None);
        assert_eq!(p.next_wake(1., 0.), None);
        p.set_paused(false);
        p.set_occluded(true);
        assert_eq!(p.mode(0.), Mode::Paused);
        p.set_occluded(false);
        assert_eq!(p.begin(2., 0.), Some(0.));
    }

    #[test]
    fn cadence_holds_rate_despite_late_wakes() {
        let interval = 1. / 30.;
        let mut c = Cadence::default();
        let mut frames = 0;
        let mut t = 0.;
        while t < 10. {
            if c.due(t, interval) {
                c.mark(t, interval);
                frames += 1;
            }
            t += 0.004;
        }
        assert!((299..=301).contains(&frames), "{frames}");
    }

    #[test]
    fn cadence_resyncs_after_a_long_gap() {
        let interval = 0.1;
        let mut c = Cadence::default();
        c.mark(0., interval);
        assert!(!c.due(0.05, interval));
        assert!(c.due(5., interval));
        c.mark(5., interval);
        assert!(!c.due(5.05, interval));
        assert!((c.next(5.01, interval) - 5.1).abs() < 1e-9);
    }

    #[test]
    fn screens_keep_separate_cadences() {
        let interval = 1. / 30.;
        let mut a = Cadence::default();
        let mut b = Cadence::default();
        a.mark(0., interval);
        b.mark(0.02, interval);
        assert!(a.due(interval, interval));
        assert!(!b.due(interval, interval));
        assert!(b.due(0.02 + interval, interval));
    }

    #[test]
    fn pause_then_resume_draws_again_at_full_rate() {
        let mut p = Pacer::new(30, 30, 5.);
        let mut c = Cadence::default();
        c.mark(0., p.interval(0.).unwrap());
        p.set_paused(true);
        assert_eq!(p.interval(0.), None);
        c.reset();
        p.set_paused(false);
        let interval = p.interval(100.).unwrap();
        assert!((interval - 1. / 30.).abs() < 1e-12);
        assert!(c.due(600., interval));
        p.set_occluded(true);
        assert_eq!(p.interval(0.), None);
        p.set_occluded(false);
        assert_eq!(p.mode(0.), Mode::Active);
    }

    #[test]
    fn meter_reports_fps_per_screen_once_per_period() {
        let mut m = FrameMeter::new(60.);
        m.reset(2, 0.);
        for _ in 0..1800 {
            m.drawn(0, 0.0001);
        }
        for _ in 0..600 {
            m.drawn(1, 0.03);
        }
        assert_eq!(m.report(30.), None);
        let line = m.report(60.).unwrap();
        assert!(line.contains("[0] 30.0 fps"), "{line}");
        assert!(line.contains("[1] 10.0 fps"), "{line}");
        assert!(line.contains("600 stalls"), "{line}");
        assert_eq!(m.report(61.), None);
        assert_eq!(m.report(200.), None);
    }

    #[test]
    fn idle_fps_never_exceeds_fps() {
        let p = Pacer::new(5, 60, 1.);
        assert_eq!(p.idle_fps, 5);
    }
}
