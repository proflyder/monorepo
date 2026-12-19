use super::AudioSource;
use super::bands::peak;
use crate::feed::Input;
use std::time::Instant;

pub const THRESHOLD: f32 = 0.12;
pub const HOLD_SECS: f64 = 1.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    System,
    Station,
}

#[derive(Clone, Debug)]
pub struct Selector {
    threshold: f32,
    hold: f64,
    heard_at: Option<f64>,
}

impl Default for Selector {
    fn default() -> Self {
        Self::new(THRESHOLD, HOLD_SECS)
    }
}

impl Selector {
    #[must_use]
    pub const fn new(threshold: f32, hold: f64) -> Self {
        Self {
            threshold,
            hold,
            heard_at: None,
        }
    }

    pub fn observe(&mut self, level: f32, now: f64) {
        if level >= self.threshold {
            self.heard_at = Some(now);
        }
    }

    #[must_use]
    pub fn choice(&self, now: f64) -> Choice {
        match self.heard_at {
            Some(at) if now - at <= self.hold => Choice::System,
            _ => Choice::Station,
        }
    }
}

pub struct Auto {
    system: Box<dyn AudioSource>,
    station: Box<dyn AudioSource>,
    selector: Selector,
    current: Choice,
    start: Instant,
    system_buf: Vec<Input>,
    station_buf: Vec<Input>,
}

impl Auto {
    #[must_use]
    pub fn new(system: Box<dyn AudioSource>, station: Box<dyn AudioSource>) -> Self {
        Self {
            system,
            station,
            selector: Selector::default(),
            current: Choice::Station,
            start: Instant::now(),
            system_buf: Vec::new(),
            station_buf: Vec::new(),
        }
    }

    #[must_use]
    pub const fn current(&self) -> Choice {
        self.current
    }

    pub fn drain_at(&mut self, now: f64, out: &mut Vec<Input>) {
        self.system.drain(&mut self.system_buf);
        self.station.drain(&mut self.station_buf);
        for input in &self.system_buf {
            if let Input::Bands(b) = input {
                self.selector.observe(peak(b), now);
            }
        }
        let next = self.selector.choice(now);
        if next != self.current {
            self.current = next;
            out.push(Input::Reset);
        }
        let (chosen, other) = match self.current {
            Choice::System => (&mut self.system_buf, &mut self.station_buf),
            Choice::Station => (&mut self.station_buf, &mut self.system_buf),
        };
        out.append(chosen);
        other.clear();
    }
}

impl AudioSource for Auto {
    fn name(&self) -> &'static str {
        "auto"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        let now = self.start.elapsed().as_secs_f64();
        self.drain_at(now, out);
    }

    fn status(&self) -> String {
        let active = match self.current {
            Choice::System => self.system.status(),
            Choice::Station => self.station.status(),
        };
        format!("auto ({active})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Scripted;
    use crate::feed::{BANDS, CONTROLS};
    use std::sync::{Arc, Mutex};

    struct Shared(Arc<Mutex<Vec<Input>>>, &'static str);

    impl AudioSource for Shared {
        fn name(&self) -> &str {
            self.1
        }

        fn drain(&mut self, out: &mut Vec<Input>) {
            out.append(&mut self.0.lock().unwrap());
        }
    }

    fn bands(v: f32) -> Input {
        Input::Bands(Box::new([v; BANDS]))
    }

    fn features() -> Input {
        Input::Features([0.5; CONTROLS])
    }

    #[test]
    fn selector_prefers_system_while_it_is_loud() {
        let mut s = Selector::new(0.1, 3.);
        assert_eq!(s.choice(0.), Choice::Station);
        s.observe(0.05, 0.);
        assert_eq!(s.choice(0.), Choice::Station);
        s.observe(0.2, 1.);
        assert_eq!(s.choice(1.), Choice::System);
        assert_eq!(s.choice(4.), Choice::System);
        assert_eq!(s.choice(4.01), Choice::Station);
        s.observe(0.1, 5.);
        assert_eq!(s.choice(5.), Choice::System);
    }

    #[test]
    fn auto_forwards_one_source_and_resets_on_switch() {
        let sys = Arc::new(Mutex::new(Vec::new()));
        let st = Arc::new(Mutex::new(Vec::new()));
        let mut auto = Auto::new(
            Box::new(Shared(sys.clone(), "wasapi")),
            Box::new(Shared(st.clone(), "station")),
        );
        let mut out = Vec::new();
        st.lock().unwrap().push(features());
        sys.lock().unwrap().push(bands(0.));
        auto.drain_at(0., &mut out);
        assert_eq!(out, vec![features()]);
        assert_eq!(auto.status(), "auto (station)");

        out.clear();
        st.lock().unwrap().push(features());
        sys.lock().unwrap().push(bands(0.5));
        auto.drain_at(1., &mut out);
        assert_eq!(out, vec![Input::Reset, bands(0.5)]);
        assert_eq!(auto.current(), Choice::System);

        out.clear();
        sys.lock().unwrap().push(bands(0.));
        auto.drain_at(2., &mut out);
        assert_eq!(out, vec![bands(0.)]);

        out.clear();
        st.lock().unwrap().push(features());
        auto.drain_at(10., &mut out);
        assert_eq!(out, vec![Input::Reset, features()]);
        assert_eq!(auto.current(), Choice::Station);
    }

    #[test]
    fn silent_system_never_steals_the_station() {
        let mut auto = Auto::new(
            Box::new(Scripted::new(vec![bands(0.01); 50])),
            Box::new(Scripted::new(vec![features()])),
        );
        let mut out = Vec::new();
        auto.drain_at(0., &mut out);
        assert_eq!(out, vec![features()]);
    }

    #[test]
    fn silent_local_capture_hands_over_to_the_station_within_a_second() {
        let sys = Arc::new(Mutex::new(Vec::new()));
        let st = Arc::new(Mutex::new(Vec::new()));
        let mut auto = Auto::new(
            Box::new(Shared(sys.clone(), "loopback")),
            Box::new(Shared(st.clone(), "station")),
        );
        let mut out = Vec::new();
        let mut tick = |t: f64, level: f32, out: &mut Vec<Input>| {
            out.clear();
            sys.lock().unwrap().push(bands(level));
            st.lock().unwrap().push(features());
            auto.drain_at(t, out);
            auto.current()
        };
        assert_eq!(tick(0., 0.5, &mut out), Choice::System);
        assert_eq!(tick(0.5, 0., &mut out), Choice::System);
        assert_eq!(tick(1., 0., &mut out), Choice::System);
        assert_eq!(tick(1.2, 0., &mut out), Choice::Station);
        assert_eq!(out, vec![Input::Reset, features()]);
        assert_eq!(tick(5., 0., &mut out), Choice::Station);
        assert_eq!(tick(5.1, 0.4, &mut out), Choice::System);
        assert_eq!(out, vec![Input::Reset, bands(0.4)]);
    }
}
