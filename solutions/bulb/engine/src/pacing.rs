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
        if self.paused || self.occluded {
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
    fn idle_fps_never_exceeds_fps() {
        let p = Pacer::new(5, 60, 1.);
        assert_eq!(p.idle_fps, 5);
    }
}
