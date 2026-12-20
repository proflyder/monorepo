use super::AudioSource;
use super::bands::power_db;
use crate::feed::Input;
use std::collections::VecDeque;
use std::time::Instant;

pub const AUDIBLE_DB: f32 = -55.;
pub const SILENT_DB: f32 = -62.;
pub const WINDOW_SECS: f64 = 1.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    System,
    Station,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    Audible(f32),
    Silent(f32),
    Stopped,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Audible(db) => write!(f, "local capture audible, RMS {db:.1} dBFS over 1 s"),
            Self::Silent(db) => write!(f, "local capture silent, RMS {db:.1} dBFS over 1 s"),
            Self::Stopped => write!(f, "local capture sent no audio for over 1 s"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Selector {
    audible_db: f32,
    silent_db: f32,
    window: f64,
    hops: VecDeque<(f64, f64)>,
    audible: bool,
    reason: Option<Reason>,
}

impl Default for Selector {
    fn default() -> Self {
        Self::new(AUDIBLE_DB, SILENT_DB, WINDOW_SECS)
    }
}

impl Selector {
    #[must_use]
    pub const fn new(audible_db: f32, silent_db: f32, window: f64) -> Self {
        Self {
            audible_db,
            silent_db,
            window,
            hops: VecDeque::new(),
            audible: false,
            reason: None,
        }
    }

    pub fn observe(&mut self, db: f32, now: f64) {
        let power = if db.is_finite() {
            10f64.powf(f64::from(db) / 10.)
        } else {
            0.
        };
        self.hops.push_back((now, power));
        self.prune(now);
        let rms = self.rms_db();
        if !self.audible && rms >= self.audible_db {
            self.audible = true;
            self.reason = Some(Reason::Audible(rms));
        } else if self.audible && rms < self.silent_db && self.window_full(now) {
            self.audible = false;
            self.reason = Some(Reason::Silent(rms));
        }
    }

    fn prune(&mut self, now: f64) {
        while self
            .hops
            .front()
            .is_some_and(|&(t, _)| now - t > self.window)
        {
            self.hops.pop_front();
        }
    }

    fn window_full(&self, now: f64) -> bool {
        self.hops
            .front()
            .is_some_and(|&(t, _)| now - t >= self.window * 0.9)
    }

    #[must_use]
    pub fn rms_db(&self) -> f32 {
        if self.hops.is_empty() {
            return f32::NEG_INFINITY;
        }
        let sum: f64 = self.hops.iter().map(|&(_, p)| p).sum();
        power_db(sum / self.hops.len() as f64)
    }

    pub fn tick(&mut self, now: f64) {
        self.prune(now);
        if self.audible && self.hops.is_empty() {
            self.audible = false;
            self.reason = Some(Reason::Stopped);
        }
    }

    #[must_use]
    pub const fn choice(&self) -> Choice {
        if self.audible {
            Choice::System
        } else {
            Choice::Station
        }
    }

    #[must_use]
    pub const fn reason(&self) -> Option<&Reason> {
        self.reason.as_ref()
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
            if let Input::Level(db) = input {
                self.selector.observe(*db, now);
            }
        }
        self.selector.tick(now);
        let next = self.selector.choice();
        if next != self.current {
            let reason = self
                .selector
                .reason()
                .map_or_else(String::new, ToString::to_string);
            crate::logfile::info(&format!(
                "audio source: {} -> {} ({reason})",
                self.label(self.current),
                self.label(next)
            ));
            self.current = next;
            out.push(Input::Reset);
        }
        let (chosen, other) = match self.current {
            Choice::System => (&mut self.system_buf, &mut self.station_buf),
            Choice::Station => (&mut self.station_buf, &mut self.system_buf),
        };
        out.extend(chosen.drain(..).filter(|i| !matches!(i, Input::Level(_))));
        other.clear();
    }

    fn label(&self, choice: Choice) -> &str {
        match choice {
            Choice::System => self.system.name(),
            Choice::Station => self.station.name(),
        }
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

    const HOP: f64 = 1. / 30.;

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

    fn feed(s: &mut Selector, levels: &[f32], from: f64) -> f64 {
        let mut t = from;
        for &db in levels {
            s.observe(db, t);
            s.tick(t);
            t += HOP;
        }
        t
    }

    fn quiet_music() -> Vec<f32> {
        (0..90)
            .map(|i| match i % 15 {
                0..=2 => -30.,
                3..=9 => -42.,
                _ => -70.,
            })
            .collect()
    }

    #[test]
    fn quiet_music_with_pauses_counts_as_audio() {
        let mut s = Selector::default();
        let end = feed(&mut s, &quiet_music(), 0.);
        assert_eq!(s.choice(), Choice::System);
        assert!(s.rms_db() > AUDIBLE_DB, "{}", s.rms_db());
        feed(&mut s, &quiet_music(), end);
        assert_eq!(s.choice(), Choice::System);
    }

    #[test]
    fn soft_passage_between_thresholds_keeps_local() {
        let mut s = Selector::default();
        let end = feed(&mut s, &[-35.; 30], 0.);
        assert_eq!(s.choice(), Choice::System);
        feed(&mut s, &[-58.; 120], end);
        assert_eq!(s.choice(), Choice::System);
    }

    #[test]
    fn noise_floor_is_silence() {
        let mut s = Selector::default();
        feed(&mut s, &[-90.; 90], 0.);
        assert_eq!(s.choice(), Choice::Station);
        let mut s = Selector::default();
        feed(&mut s, &[f32::NEG_INFINITY; 90], 0.);
        assert_eq!(s.choice(), Choice::Station);
    }

    #[test]
    fn true_silence_hands_over_after_a_full_window() {
        let mut s = Selector::default();
        let end = feed(&mut s, &[-25.; 30], 0.);
        assert_eq!(s.choice(), Choice::System);
        let mid = feed(&mut s, &[-100.; 20], end);
        assert_eq!(s.choice(), Choice::System);
        feed(&mut s, &[-100.; 20], mid);
        assert_eq!(s.choice(), Choice::Station);
        assert!(matches!(s.reason(), Some(Reason::Silent(_))));
    }

    #[test]
    fn stalled_capture_counts_as_silent() {
        let mut s = Selector::default();
        feed(&mut s, &[-25.; 30], 0.);
        s.tick(1.5);
        assert_eq!(s.choice(), Choice::System);
        s.tick(2.2);
        assert_eq!(s.choice(), Choice::Station);
        assert_eq!(s.reason(), Some(&Reason::Stopped));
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
        sys.lock().unwrap().extend([Input::Level(-100.), bands(0.)]);
        auto.drain_at(0., &mut out);
        assert_eq!(out, vec![features()]);
        assert_eq!(auto.status(), "auto (station)");

        out.clear();
        st.lock().unwrap().push(features());
        sys.lock().unwrap().extend([Input::Level(-20.), bands(0.5)]);
        auto.drain_at(1., &mut out);
        assert_eq!(out, vec![Input::Reset, bands(0.5)]);
        assert_eq!(auto.current(), Choice::System);

        out.clear();
        st.lock().unwrap().push(features());
        auto.drain_at(10., &mut out);
        assert_eq!(out, vec![Input::Reset, features()]);
        assert_eq!(auto.current(), Choice::Station);
    }

    #[test]
    fn silent_system_never_steals_the_station() {
        let mut frames = Vec::new();
        for _ in 0..50 {
            frames.extend([Input::Level(-96.), bands(0.01)]);
        }
        let mut auto = Auto::new(
            Box::new(Scripted::new(frames)),
            Box::new(Scripted::new(vec![features()])),
        );
        let mut out = Vec::new();
        auto.drain_at(0., &mut out);
        assert_eq!(out, vec![features()]);
    }

    #[test]
    fn quiet_local_music_keeps_local_bands_over_station_frames() {
        let sys = Arc::new(Mutex::new(Vec::new()));
        let st = Arc::new(Mutex::new(Vec::new()));
        let mut auto = Auto::new(
            Box::new(Shared(sys.clone(), "wasapi")),
            Box::new(Shared(st.clone(), "station")),
        );
        let mut out = Vec::new();
        for (i, db) in quiet_music().into_iter().cycle().take(300).enumerate() {
            let band = if db > -50. { 0.1 } else { 0.02 };
            sys.lock().unwrap().extend([Input::Level(db), bands(band)]);
            st.lock().unwrap().push(features());
            auto.drain_at(i as f64 * HOP, &mut out);
            if i > 0 {
                assert_eq!(auto.current(), Choice::System, "hop {i}");
            }
        }
        assert!(
            !out.iter()
                .any(|i| matches!(i, Input::Features(_) | Input::Level(_)))
        );
    }
}
