#[cfg(target_os = "macos")]
pub mod coreaudio;

use super::AudioSource;
use super::bands::{Analyzer, Captured};
use crate::feed::Input;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const RING_FRAMES: usize = 1 << 16;
pub const HINT_AFTER: Duration = Duration::from_secs(10);
pub const SLEEP_GAP: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(10);
const POLL: Duration = Duration::from_secs(1);
const PLAYING_POLL: Duration = Duration::from_millis(250);
const IDLE_AFTER: Duration = Duration::from_secs(5);
const STALLED_AFTER: Duration = Duration::from_secs(5);
const ZEROS_AFTER: Duration = Duration::from_secs(30);
const QUIET_RESTART_MAX: Duration = Duration::from_secs(120);
const RETRY: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(30);

pub const CHECK_SETTING: &str = "allow Bulb under System Settings, Privacy & Security, Screen & System Audio Recording, System Audio Recording Only";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    ProcessTap,
    ScreenCapture,
}

impl Backend {
    #[must_use]
    pub fn for_version(major: isize, minor: isize) -> Self {
        if (major, minor) >= (14, 2) {
            Self::ProcessTap
        } else {
            Self::ScreenCapture
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StreamFormat {
    pub rate: f64,
    pub channels: u32,
    pub bits: u32,
    pub linear_pcm: bool,
    pub float: bool,
}

impl StreamFormat {
    pub fn sample_rate(&self) -> Result<u32, String> {
        let supported = self.linear_pcm
            && self.float
            && self.bits == 32
            && self.channels > 0
            && (8_000. ..=768_000.).contains(&self.rate);
        if supported {
            Ok(self.rate.round() as u32)
        } else {
            Err(format!("unsupported tap format {self:?}"))
        }
    }
}

#[derive(Clone, Copy)]
pub struct Plane<'a> {
    pub samples: &'a [f32],
    pub channels: usize,
}

pub struct Ring {
    slots: Box<[AtomicU64]>,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl Ring {
    #[must_use]
    pub fn new(frames: usize) -> Self {
        Self {
            slots: (0..frames.next_power_of_two())
                .map(|_| AtomicU64::new(0))
                .collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    fn write(&self, frames: impl Iterator<Item = (f32, f32)>) {
        let mut head = self.head.load(Ordering::Relaxed);
        let free = self.slots.len() - head.wrapping_sub(self.tail.load(Ordering::Acquire));
        for (l, r) in frames.take(free) {
            let packed = u64::from(l.to_bits()) << 32 | u64::from(r.to_bits());
            self.slots[head & (self.slots.len() - 1)].store(packed, Ordering::Relaxed);
            head = head.wrapping_add(1);
        }
        self.head.store(head, Ordering::Release);
    }

    pub fn push(&self, first: Plane, second: Option<Plane>) {
        let step = first.channels.max(1);
        let left = first.samples.iter().step_by(step).copied();
        if step > 1 {
            self.write(first.samples.chunks_exact(step).map(|f| (f[0], f[1])));
        } else if let Some(second) = second {
            let right = second.samples.iter().step_by(second.channels.max(1));
            self.write(left.zip(right.copied()));
        } else {
            self.write(left.map(|v| (v, v)));
        }
    }

    pub fn drain(&self, out: &mut Vec<f32>) {
        let mut tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        while tail != head {
            let packed = self.slots[tail & (self.slots.len() - 1)].load(Ordering::Relaxed);
            out.extend([
                f32::from_bits((packed >> 32) as u32),
                f32::from_bits(packed as u32),
            ]);
            tail = tail.wrapping_add(1);
        }
        self.tail.store(tail, Ordering::Release);
    }
}

#[must_use]
pub fn has_sound(samples: &[f32]) -> bool {
    samples.iter().any(|&v| v != 0.)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub device: u32,
    pub rate: u32,
}

pub trait Hal {
    type Io;

    fn route(&self) -> Route;
    fn others_playing(&self) -> bool;
    fn create_tap(&self) -> Result<u32, String>;
    fn tap_rate(&self, tap: u32) -> Result<u32, String>;
    fn create_device(&self, tap: u32) -> Result<u32, String>;
    fn create_io(&self, device: u32, ring: &Arc<Ring>) -> Result<Self::Io, String>;
    fn start(&self, device: u32, io: &Self::Io) -> Result<(), String>;
    fn stop(&self, device: u32, io: &Self::Io);
    fn destroy_io(&self, device: u32, io: Self::Io);
    fn destroy_device(&self, device: u32);
    fn destroy_tap(&self, tap: u32);
}

pub struct Capture<'a, H: Hal> {
    hal: &'a H,
    rate: u32,
    tap: u32,
    device: Option<u32>,
    io: Option<H::Io>,
    started: bool,
}

impl<'a, H: Hal> Capture<'a, H> {
    pub fn open(hal: &'a H, ring: &Arc<Ring>) -> Result<Self, String> {
        let mut capture = Self {
            hal,
            rate: 0,
            tap: hal.create_tap()?,
            device: None,
            io: None,
            started: false,
        };
        capture.rate = hal.tap_rate(capture.tap)?;
        let device = hal.create_device(capture.tap)?;
        capture.device = Some(device);
        let io = capture.io.insert(hal.create_io(device, ring)?);
        hal.start(device, io)?;
        capture.started = true;
        Ok(capture)
    }

    #[must_use]
    pub const fn rate(&self) -> u32 {
        self.rate
    }

    fn live_rate(&self) -> Option<u32> {
        self.hal.tap_rate(self.tap).ok()
    }
}

impl<H: Hal> Drop for Capture<'_, H> {
    fn drop(&mut self) {
        if let Some(device) = self.device {
            if let Some(io) = self.io.take() {
                if self.started {
                    self.hal.stop(device, &io);
                }
                self.hal.destroy_io(device, io);
            }
            self.hal.destroy_device(device);
        }
        self.hal.destroy_tap(self.tap);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moment {
    pub awake: Duration,
    pub wall: Duration,
}

struct Clock(Instant);

impl Clock {
    fn now(&self) -> Moment {
        Moment {
            awake: self.0.elapsed(),
            wall: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vitals {
    pub now: Moment,
    pub route: Route,
    pub tap_rate: Option<u32>,
    pub frames: usize,
    pub sound: bool,
    pub others_playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Woke,
    RouteChanged,
    FormatChanged,
    Quiet,
    Idle,
}

impl Restart {
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Woke => "the Mac woke up",
            Self::RouteChanged => "the default output or its sample rate changed",
            Self::FormatChanged => "the tap changed its format or went away",
            Self::Quiet => "no sound arrives while something plays",
            Self::Idle => "nothing plays",
        }
    }

    const fn is_routine(self) -> bool {
        matches!(self, Self::Quiet | Self::Idle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    OnlyZeros,
    SoundIsBack,
}

#[derive(Debug, Default)]
pub struct Watch {
    route: Route,
    rate: u32,
    last: Moment,
    quiet_since: Option<Duration>,
    idle_since: Option<Duration>,
    zeros: bool,
    quiet_restarts: u32,
    hinted: bool,
}

impl Watch {
    pub const fn begin(&mut self, route: Route, rate: u32, now: Moment) {
        self.route = route;
        self.rate = rate;
        self.last = now;
        self.quiet_since = None;
        self.idle_since = None;
        self.zeros = false;
    }

    #[must_use]
    pub const fn hinted(&self) -> bool {
        self.hinted
    }

    pub fn note(&mut self, v: &Vitals) -> Option<Note> {
        if v.sound {
            self.quiet_since = None;
            self.zeros = false;
            self.quiet_restarts = 0;
            return std::mem::take(&mut self.hinted).then_some(Note::SoundIsBack);
        }
        if !v.others_playing {
            self.quiet_since = None;
            self.zeros = false;
            return None;
        }
        self.quiet_since.get_or_insert(v.now.awake);
        self.zeros |= v.frames > 0;
        if self.hinted || !self.zeros || self.quiet_for(v.now) < HINT_AFTER {
            return None;
        }
        self.hinted = true;
        Some(Note::OnlyZeros)
    }

    pub fn restart(&mut self, v: &Vitals) -> Option<Restart> {
        let awake = v.now.awake.saturating_sub(self.last.awake);
        let wall = v.now.wall.saturating_sub(self.last.wall);
        self.last = v.now;
        if wall.saturating_sub(awake) > SLEEP_GAP {
            return Some(Restart::Woke);
        }
        if v.route != self.route {
            return Some(Restart::RouteChanged);
        }
        if v.tap_rate != Some(self.rate) {
            return Some(Restart::FormatChanged);
        }
        if self.quiet_since.is_some() && self.quiet_for(v.now) >= self.patience() {
            self.quiet_restarts += 1;
            return Some(Restart::Quiet);
        }
        if v.sound || v.others_playing {
            self.idle_since = None;
            return None;
        }
        let since = *self.idle_since.get_or_insert(v.now.awake);
        (v.now.awake.saturating_sub(since) >= IDLE_AFTER).then_some(Restart::Idle)
    }

    fn quiet_for(&self, now: Moment) -> Duration {
        self.quiet_since
            .map_or(Duration::ZERO, |since| now.awake.saturating_sub(since))
    }

    fn patience(&self) -> Duration {
        let first = if self.zeros {
            ZEROS_AFTER
        } else {
            STALLED_AFTER
        };
        doubled(first, self.quiet_restarts, QUIET_RESTART_MAX)
    }
}

fn doubled(first: Duration, times: u32, max: Duration) -> Duration {
    first.saturating_mul(1 << times.min(16)).min(max)
}

struct Status {
    text: Mutex<String>,
    closed: AtomicBool,
}

impl Status {
    fn set(&self, text: String) {
        if let Ok(mut t) = self.text.lock() {
            *t = text;
        }
    }

    fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn nap(&self, time: Duration) {
        let start = Instant::now();
        while !self.closed() && start.elapsed() < time {
            std::thread::sleep(TICK);
        }
    }
}

struct Worker<H: Hal> {
    hal: H,
    tx: Sender<Captured>,
    status: Arc<Status>,
    clock: Clock,
    watch: Watch,
}

impl<H: Hal> Worker<H> {
    fn run(mut self) {
        let mut failures = 0;
        let mut logged = String::new();
        while !self.status.closed() {
            match self.session() {
                Ok(restart) => {
                    failures = 0;
                    logged.clear();
                    if let Some(why) = restart.filter(|r| !r.is_routine()) {
                        crate::logfile::info(&format!(
                            "system audio: capture is rebuilt, {}",
                            why.describe()
                        ));
                    }
                }
                Err(e) => {
                    let text = format!("system audio: {e}");
                    if text != logged {
                        crate::logfile::error(&text);
                        logged.clone_from(&text);
                    }
                    self.status.set(text);
                    self.status.nap(doubled(RETRY, failures, RETRY_MAX));
                    failures += 1;
                }
            }
        }
    }

    fn wait_for_playback(&self) {
        if self.hal.others_playing() {
            return;
        }
        self.status.set("system audio: nothing plays".into());
        while !self.status.closed() && !self.hal.others_playing() {
            self.status.nap(PLAYING_POLL);
        }
    }

    fn session(&mut self) -> Result<Option<Restart>, String> {
        self.wait_for_playback();
        if self.status.closed() {
            return Ok(None);
        }
        let route = self.hal.route();
        let ring = Arc::new(Ring::new(RING_FRAMES));
        let capture = Capture::open(&self.hal, &ring)?;
        let rate = capture.rate();
        self.watch.begin(route, rate, self.clock.now());
        self.status.set(status_text(rate, self.watch.hinted()));
        let mut analyzer = Analyzer::new(rate);
        let (mut samples, mut bands, mut captured) = (Vec::new(), Vec::new(), Vec::new());
        let (mut frames, mut sound, mut polled) = (0, false, Instant::now());
        while !self.status.closed() {
            std::thread::sleep(TICK);
            samples.clear();
            ring.drain(&mut samples);
            frames += samples.len() / 2;
            sound |= has_sound(&samples);
            analyzer.push_interleaved(&samples, 2, &mut bands);
            analyzer.captured(&mut bands, &mut captured);
            for frame in captured.drain(..) {
                if self.tx.send(frame).is_err() {
                    return Ok(None);
                }
            }
            if polled.elapsed() < POLL {
                continue;
            }
            polled = Instant::now();
            let heard = std::mem::take(&mut sound);
            let vitals = Vitals {
                now: self.clock.now(),
                route: self.hal.route(),
                tap_rate: capture.live_rate(),
                frames: std::mem::take(&mut frames),
                sound: heard,
                others_playing: !heard && self.hal.others_playing(),
            };
            if let Some(note) = self.watch.note(&vitals) {
                crate::logfile::info(&note_text(note));
                self.status.set(status_text(rate, self.watch.hinted()));
            }
            if let Some(why) = self.watch.restart(&vitals) {
                return Ok(Some(why));
            }
        }
        Ok(None)
    }
}

fn status_text(rate: u32, hinted: bool) -> String {
    if hinted {
        format!("system audio: only zeros; {CHECK_SETTING}")
    } else {
        format!("system audio (Core Audio tap, {rate} Hz)")
    }
}

fn note_text(note: Note) -> String {
    match note {
        Note::OnlyZeros => format!(
            "system audio: the tap gives only zeros while something plays; if it is audible, {CHECK_SETTING}"
        ),
        Note::SoundIsBack => "system audio: the tap delivers sound".into(),
    }
}

pub struct TapSource {
    rx: Receiver<Captured>,
    status: Arc<Status>,
}

impl TapSource {
    pub fn spawn<H: Hal + Send + 'static>(hal: H) -> Result<Self, String> {
        let (tx, rx) = channel();
        let status = Arc::new(Status {
            text: Mutex::new("system audio: starting".into()),
            closed: AtomicBool::new(false),
        });
        let worker = Worker {
            hal,
            tx,
            status: status.clone(),
            clock: Clock(Instant::now()),
            watch: Watch::default(),
        };
        std::thread::Builder::new()
            .name("bulb-tap".into())
            .spawn(move || worker.run())
            .map_err(|e| format!("system audio: {e}"))?;
        Ok(Self { rx, status })
    }
}

impl Drop for TapSource {
    fn drop(&mut self) {
        self.status.closed.store(true, Ordering::SeqCst);
    }
}

impl AudioSource for TapSource {
    fn name(&self) -> &'static str {
        "core-audio-tap"
    }

    fn drain(&mut self, out: &mut Vec<Input>) {
        for (bands, db) in self.rx.try_iter() {
            out.push(Input::Level(db));
            out.push(Input::Bands(bands));
        }
    }

    fn status(&self) -> String {
        self.status
            .text
            .lock()
            .map_or_else(|_| "system audio".into(), |t| t.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Fake {
        calls: Arc<Mutex<Vec<&'static str>>>,
        fails: Option<&'static str>,
        level: f32,
        rate: u32,
        playing: Arc<AtomicBool>,
    }

    impl Fake {
        fn failing(step: &'static str) -> Self {
            Self {
                fails: Some(step),
                ..Self::default()
            }
        }

        fn step(&self, name: &'static str) -> Result<u32, String> {
            if self.fails == Some(name) {
                return Err(name.into());
            }
            self.calls.lock().unwrap().push(name);
            Ok(7)
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Hal for Fake {
        type Io = ();

        fn route(&self) -> Route {
            Route::default()
        }
        fn others_playing(&self) -> bool {
            self.playing.load(Ordering::SeqCst)
        }
        fn create_tap(&self) -> Result<u32, String> {
            self.step("tap")
        }
        fn tap_rate(&self, _: u32) -> Result<u32, String> {
            if self.fails == Some("rate") {
                return Err("rate".into());
            }
            Ok(self.rate)
        }
        fn create_device(&self, _: u32) -> Result<u32, String> {
            self.step("device")
        }
        fn create_io(&self, _: u32, ring: &Arc<Ring>) -> Result<(), String> {
            let samples = vec![self.level; 9_600];
            ring.push(plane(&samples, 2), None);
            self.step("io").map(|_| ())
        }
        fn start(&self, _: u32, (): &()) -> Result<(), String> {
            self.step("start").map(|_| ())
        }
        fn stop(&self, _: u32, (): &()) {
            self.step("stop").unwrap();
        }
        fn destroy_io(&self, _: u32, (): ()) {
            self.step("-io").unwrap();
        }
        fn destroy_device(&self, _: u32) {
            self.step("-device").unwrap();
        }
        fn destroy_tap(&self, _: u32) {
            self.step("-tap").unwrap();
        }
    }

    const fn plane(samples: &[f32], channels: usize) -> Plane<'_> {
        Plane { samples, channels }
    }

    fn drained(ring: &Ring) -> Vec<f32> {
        let mut out = Vec::new();
        ring.drain(&mut out);
        out
    }

    const ROUTE: Route = Route {
        device: 40,
        rate: 48_000,
    };

    fn at(secs: u64) -> Moment {
        Moment {
            awake: Duration::from_secs(secs),
            wall: Duration::from_secs(1_000 + secs),
        }
    }

    fn vitals(secs: u64) -> Vitals {
        Vitals {
            now: at(secs),
            route: ROUTE,
            tap_rate: Some(48_000),
            frames: 48_000,
            sound: false,
            others_playing: true,
        }
    }

    fn watch() -> Watch {
        let mut w = Watch::default();
        w.begin(ROUTE, 48_000, at(0));
        w
    }

    fn step(w: &mut Watch, v: &Vitals) -> (Option<Note>, Option<Restart>) {
        (w.note(v), w.restart(v))
    }

    #[test]
    fn taps_are_used_from_macos_14_2() {
        for (major, minor) in [(13, 0), (13, 7), (14, 0), (14, 1)] {
            assert_eq!(Backend::for_version(major, minor), Backend::ScreenCapture);
        }
        for (major, minor) in [(14, 2), (14, 7), (15, 0), (27, 3)] {
            assert_eq!(Backend::for_version(major, minor), Backend::ProcessTap);
        }
    }

    #[test]
    fn the_tap_rate_is_taken_as_reported_and_other_formats_are_refused() {
        let ok = StreamFormat {
            rate: 44_100.,
            channels: 2,
            bits: 32,
            linear_pcm: true,
            float: true,
        };
        assert_eq!(ok.sample_rate(), Ok(44_100));
        assert_eq!(
            StreamFormat {
                rate: 96_000.,
                channels: 1,
                ..ok
            }
            .sample_rate(),
            Ok(96_000)
        );
        for bad in [
            StreamFormat { float: false, ..ok },
            StreamFormat { bits: 16, ..ok },
            StreamFormat { channels: 0, ..ok },
            StreamFormat { rate: 0., ..ok },
            StreamFormat {
                rate: f64::NAN,
                ..ok
            },
            StreamFormat {
                linear_pcm: false,
                ..ok
            },
        ] {
            assert!(bad.sample_rate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn every_buffer_layout_becomes_stereo() {
        let ring = Ring::new(16);
        ring.push(plane(&[1., 2., 3., 4.], 2), None);
        assert_eq!(drained(&ring), [1., 2., 3., 4.]);
        ring.push(plane(&[1., 3.], 1), Some(plane(&[2., 4.], 1)));
        assert_eq!(drained(&ring), [1., 2., 3., 4.]);
        ring.push(plane(&[1., 2.], 1), None);
        assert_eq!(drained(&ring), [1., 1., 2., 2.]);
        ring.push(plane(&[1., 2., 9., 3., 4., 9., 5.], 3), None);
        assert_eq!(drained(&ring), [1., 2., 3., 4.]);
        ring.push(plane(&[], 0), None);
        assert!(drained(&ring).is_empty());
    }

    #[test]
    fn a_full_ring_drops_new_frames_and_wraps() {
        let ring = Ring::new(4);
        ring.push(plane(&[1., 2., 3.], 1), None);
        assert_eq!(drained(&ring).len(), 6);
        ring.push(plane(&[1., 2., 3., 4., 5., 6.], 1), None);
        assert_eq!(drained(&ring), [1., 1., 2., 2., 3., 3., 4., 4.]);
        assert!(drained(&ring).is_empty());
    }

    #[test]
    fn only_exact_zeros_count_as_no_sound() {
        assert!(!has_sound(&[]));
        assert!(!has_sound(&[0., -0., 0.]));
        assert!(has_sound(&[0., 1e-30]));
    }

    #[test]
    fn capture_is_released_in_reverse_order() {
        let hal = Fake::default();
        drop(Capture::open(&hal, &Arc::new(Ring::new(4))).unwrap());
        assert_eq!(
            hal.calls(),
            [
                "tap", "device", "io", "start", "stop", "-io", "-device", "-tap"
            ]
        );
    }

    #[test]
    fn a_failed_step_releases_only_what_was_created() {
        let cases: [(&str, &[&str]); 5] = [
            ("tap", &[]),
            ("rate", &["tap", "-tap"]),
            ("device", &["tap", "-tap"]),
            ("io", &["tap", "device", "-device", "-tap"]),
            ("start", &["tap", "device", "io", "-io", "-device", "-tap"]),
        ];
        for (step, calls) in cases {
            let hal = Fake::failing(step);
            let result = Capture::open(&hal, &Arc::new(Ring::new(4)));
            assert_eq!(result.err().as_deref(), Some(step));
            assert_eq!(hal.calls(), calls, "{step}");
        }
    }

    #[test]
    fn the_source_delivers_bands_and_releases_on_drop() {
        let hal = Fake {
            level: 0.5,
            rate: 48_000,
            playing: Arc::new(true.into()),
            ..Fake::default()
        };
        let mut source = TapSource::spawn(hal.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut out = Vec::new();
        while out.len() < 6 && Instant::now() < deadline {
            source.drain(&mut out);
            std::thread::sleep(TICK);
        }
        let Some(Input::Level(db)) = out.first() else {
            panic!("no level first: {}", out.len());
        };
        assert!((db + 6.02).abs() < 0.1, "{db}");
        assert!(matches!(out[1], Input::Bands(_)));
        assert_eq!(source.status(), "system audio (Core Audio tap, 48000 Hz)");
        drop(source);
        while hal.calls().last() != Some(&"-tap") && Instant::now() < deadline {
            std::thread::sleep(TICK);
        }
        assert_eq!(hal.calls()[4..], ["stop", "-io", "-device", "-tap"]);
    }

    #[test]
    fn a_new_output_rate_format_or_wake_rebuilds_the_capture() {
        let calm = Vitals {
            others_playing: false,
            ..vitals(1)
        };
        assert_eq!(watch().restart(&calm), None);
        let moved = Route {
            device: 41,
            ..ROUTE
        };
        let faster = Route {
            rate: 96_000,
            ..ROUTE
        };
        for route in [moved, faster] {
            assert_eq!(
                watch().restart(&Vitals { route, ..calm }),
                Some(Restart::RouteChanged)
            );
        }
        for tap_rate in [Some(44_100), None] {
            assert_eq!(
                watch().restart(&Vitals { tap_rate, ..calm }),
                Some(Restart::FormatChanged)
            );
        }
        let mut slept = calm;
        slept.now.wall += Duration::from_secs(600);
        assert_eq!(watch().restart(&slept), Some(Restart::Woke));
        let mut clock_set_back = calm;
        clock_set_back.now.wall = Duration::ZERO;
        assert_eq!(watch().restart(&clock_set_back), None);
    }

    #[test]
    fn zeros_while_something_plays_are_reported_once_per_change() {
        let mut w = watch();
        let mut notes = Vec::new();
        for t in 1..=25 {
            notes.extend(w.note(&vitals(t)));
        }
        w.begin(ROUTE, 48_000, at(26));
        for t in 27..=60 {
            notes.extend(w.note(&vitals(t)));
        }
        assert_eq!(notes, [Note::OnlyZeros]);
        assert!(w.hinted());
        let heard = Vitals {
            sound: true,
            ..vitals(61)
        };
        assert_eq!(w.note(&heard), Some(Note::SoundIsBack));
        assert_eq!(w.note(&heard), None);
        for t in 62..=80 {
            notes.extend(w.note(&vitals(t)));
        }
        assert_eq!(notes, [Note::OnlyZeros, Note::OnlyZeros]);
    }

    fn wait_until(what: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !what() && Instant::now() < deadline {
            std::thread::sleep(TICK);
        }
        what()
    }

    #[test]
    fn the_tap_exists_only_while_something_plays() {
        let hal = Fake {
            rate: 48_000,
            ..Fake::default()
        };
        let source = TapSource::spawn(hal.clone()).unwrap();
        assert!(wait_until(
            || source.status() == "system audio: nothing plays"
        ));
        assert!(hal.calls().is_empty());
        hal.playing.store(true, Ordering::SeqCst);
        assert!(wait_until(|| hal.calls().last() == Some(&"start")));
        hal.playing.store(false, Ordering::SeqCst);
        assert!(wait_until(|| hal.calls().last() == Some(&"-tap")));
        assert!(wait_until(
            || source.status() == "system audio: nothing plays"
        ));
        assert_eq!(hal.calls().len(), 8);
    }

    #[test]
    fn the_capture_closes_after_playback_has_been_off_for_a_while() {
        let mut w = watch();
        let off = |t| Vitals {
            others_playing: false,
            ..vitals(t)
        };
        for t in 1..=5 {
            assert_eq!(step(&mut w, &off(t)), (None, None));
        }
        assert_eq!(step(&mut w, &vitals(6)), (None, None));
        for t in 7..=11 {
            assert_eq!(step(&mut w, &off(t)), (None, None));
        }
        assert_eq!(step(&mut w, &off(12)), (None, Some(Restart::Idle)));
    }

    fn quiet_restarts(frames: usize) -> Vec<u64> {
        let mut w = watch();
        let mut restarts = Vec::new();
        for t in 1..=400 {
            let v = Vitals {
                frames,
                ..vitals(t)
            };
            if step(&mut w, &v).1 == Some(Restart::Quiet) {
                restarts.push(t);
                w.begin(ROUTE, 48_000, at(t));
            }
        }
        restarts
    }

    #[test]
    fn quiet_captures_are_rebuilt_less_and_less_often() {
        assert_eq!(quiet_restarts(48_000), [31, 92, 213, 334]);
        assert_eq!(quiet_restarts(0)[..4], [6, 17, 38, 79]);
    }

    #[test]
    fn a_stalled_capture_is_not_called_zeros() {
        let mut w = watch();
        for t in 1..=60 {
            let v = Vitals {
                frames: 0,
                ..vitals(t)
            };
            assert_eq!(w.note(&v), None);
        }
    }
}
