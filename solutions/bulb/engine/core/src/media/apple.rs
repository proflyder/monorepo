use super::{NowPlaying, Playback, TimelineSample, pick};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
mod events;

#[cfg(target_os = "macos")]
pub use events::spawn;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player {
    pub name: &'static str,
    pub bundle: &'static str,
    pub notification: &'static str,
    pub duration_unit: u32,
    pub notified_duration_key: &'static str,
}

pub const PLAYERS: [Player; 2] = [
    Player {
        name: "Spotify",
        bundle: "com.spotify.client",
        notification: "com.spotify.client.PlaybackStateChanged",
        duration_unit: 1000,
        notified_duration_key: "Duration",
    },
    Player {
        name: "Music",
        bundle: "com.apple.Music",
        notification: "com.apple.Music.playerInfo",
        duration_unit: 1,
        notified_duration_key: "Total Time",
    },
];

pub const NOTIFIED_DURATION_UNIT: f64 = 1000.;
pub const NOT_AUTHORIZED: isize = -1743;
pub const CHECK: Duration = Duration::from_secs(5);
pub const RECONCILE_PLAYING: Duration = Duration::from_secs(5);
pub const RECONCILE_QUIET: Duration = Duration::from_secs(30);
pub const DENIED_RETRY: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub playback: Playback,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
}

impl Track {
    #[must_use]
    pub fn now_playing(&self) -> Option<NowPlaying> {
        if self.playback == Playback::Stopped {
            return None;
        }
        let mut n = NowPlaying::new(&self.title, &self.artist, &self.album, self.playback);
        n.timeline = match (self.position, self.duration) {
            (Some(position), Some(duration))
                if position.is_finite() && duration.is_finite() && duration > 0. =>
            {
                Some(TimelineSample {
                    position: position.clamp(0., duration),
                    duration,
                })
            }
            _ => None,
        };
        n.has_media().then_some(n)
    }
}

#[must_use]
pub fn notified_playback(state: &str) -> Playback {
    match state.trim().to_ascii_lowercase().as_str() {
        "playing" | "fast forwarding" | "rewinding" => Playback::Playing,
        "paused" => Playback::Paused,
        "stopped" => Playback::Stopped,
        _ => Playback::Unknown,
    }
}

#[must_use]
pub const fn scripted_playback(code: &[u8; 4]) -> Playback {
    match code {
        b"kPSP" | b"kPSF" | b"kPSR" => Playback::Playing,
        b"kPSp" => Playback::Paused,
        b"kPSS" => Playback::Stopped,
        _ => Playback::Unknown,
    }
}

pub trait UserInfo {
    fn text(&self, key: &str) -> Option<String>;
    fn number(&self, key: &str) -> Option<f64>;
}

#[must_use]
pub fn notified_track(player: &Player, info: &impl UserInfo) -> Track {
    let text = |key| info.text(key).unwrap_or_default();
    Track {
        playback: notified_playback(&text("Player State")),
        title: text("Name"),
        artist: text("Artist"),
        album: text("Album"),
        position: info.number("Playback Position"),
        duration: info
            .number(player.notified_duration_key)
            .map(|d| d / NOTIFIED_DURATION_UNIT),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub player: usize,
    pub at: Instant,
    pub track: Track,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Track(Track),
    Denied,
    Failed,
}

pub trait Desk {
    type App;
    fn running(&self, player: &Player) -> Option<Self::App>;
    fn read(&self, player: &Player, app: &Self::App) -> Read;
}

#[derive(Clone, Debug, Default)]
struct Slot {
    seen: Option<(NowPlaying, Instant)>,
    read_at: Option<Instant>,
    denied_at: Option<Instant>,
}

impl Slot {
    fn see(&mut self, track: &Track, at: Instant) {
        self.seen = track.now_playing().map(|n| (n, at));
    }

    fn event(&mut self, track: &Track, at: Instant) {
        self.see(track, at);
        if self
            .seen
            .as_ref()
            .is_some_and(|(n, _)| n.timeline.is_none())
        {
            self.read_at = None;
        }
    }

    fn due(&self, now: Instant) -> bool {
        let playing = self
            .seen
            .as_ref()
            .is_some_and(|(n, _)| n.playback == Playback::Playing);
        let period = if playing {
            RECONCILE_PLAYING
        } else {
            RECONCILE_QUIET
        };
        self.read_at
            .is_none_or(|at| now.saturating_duration_since(at) >= period)
    }

    fn denied(&self, now: Instant) -> bool {
        self.denied_at
            .is_some_and(|at| now.saturating_duration_since(at) < DENIED_RETRY)
    }

    fn current(&self, now: Instant) -> Option<NowPlaying> {
        let (seen, at) = self.seen.as_ref()?;
        let mut n = seen.clone();
        if n.playback == Playback::Playing
            && let Some(t) = n.timeline.as_mut()
        {
            let elapsed = now.saturating_duration_since(*at).as_secs_f64();
            t.position = (t.position + elapsed).min(t.duration);
        }
        Some(n)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tracker {
    slots: [Slot; PLAYERS.len()],
}

impl Tracker {
    pub fn event(&mut self, event: &Event) {
        if let Some(slot) = self.slots.get_mut(event.player) {
            slot.event(&event.track, event.at);
        }
    }

    pub fn reconcile_now(&mut self) {
        for slot in &mut self.slots {
            slot.read_at = None;
        }
    }

    pub fn step(&mut self, desk: &impl Desk, clock: impl Fn() -> Instant) -> Option<NowPlaying> {
        for (player, slot) in PLAYERS.iter().zip(&mut self.slots) {
            if slot.denied(clock()) {
                slot.seen = None;
                continue;
            }
            let Some(app) = desk.running(player) else {
                slot.seen = None;
                slot.read_at = None;
                continue;
            };
            if !slot.due(clock()) {
                continue;
            }
            let read = desk.read(player, &app);
            let now = clock();
            slot.read_at = Some(now);
            match read {
                Read::Track(track) => {
                    slot.denied_at = None;
                    slot.see(&track, now);
                }
                Read::Denied => {
                    if slot.denied_at.is_none() {
                        crate::logfile::info(&format!(
                            "automation access to {} denied; enable it in System Settings > Privacy & Security > Automation",
                            player.name
                        ));
                    }
                    slot.denied_at = Some(now);
                    slot.read_at = None;
                    slot.seen = None;
                }
                Read::Failed => {}
            }
        }
        let now = clock();
        pick(self.slots.iter().map(|slot| slot.current(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    #[derive(Default)]
    struct Info {
        texts: HashMap<&'static str, &'static str>,
        numbers: HashMap<&'static str, f64>,
    }

    impl UserInfo for Info {
        fn text(&self, key: &str) -> Option<String> {
            self.texts.get(key).map(|v| (*v).to_owned())
        }

        fn number(&self, key: &str) -> Option<f64> {
            self.numbers.get(key).copied()
        }
    }

    fn info(state: &'static str, numbers: &[(&'static str, f64)]) -> Info {
        Info {
            texts: HashMap::from([
                ("Player State", state),
                ("Name", "Song"),
                ("Artist", "Band"),
                ("Album", "LP"),
            ]),
            numbers: numbers.iter().copied().collect(),
        }
    }

    fn track(playback: Playback, position: f64) -> Track {
        Track {
            playback,
            title: "Song".into(),
            artist: "Band".into(),
            album: "LP".into(),
            position: Some(position),
            duration: Some(200.),
        }
    }

    struct FakeDesk {
        running: Cell<bool>,
        read: RefCell<Read>,
        reads: Cell<usize>,
    }

    impl FakeDesk {
        fn new(read: Read) -> Self {
            Self {
                running: Cell::new(true),
                read: RefCell::new(read),
                reads: Cell::new(0),
            }
        }
    }

    impl Desk for FakeDesk {
        type App = ();

        fn running(&self, player: &Player) -> Option<()> {
            (player.name == "Spotify" && self.running.get()).then_some(())
        }

        fn read(&self, _: &Player, (): &()) -> Read {
            self.reads.set(self.reads.get() + 1);
            self.read.borrow().clone()
        }
    }

    fn position(n: Option<NowPlaying>) -> f64 {
        n.unwrap().timeline.unwrap().position
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn spotify_notification_has_everything() {
        let info = info(
            "Playing",
            &[("Playback Position", 12.5), ("Duration", 200_250.)],
        );
        let n = notified_track(&PLAYERS[0], &info).now_playing().unwrap();
        assert_eq!(
            (n.title.as_str(), n.artist.as_str(), n.album.as_str()),
            ("Song", "Band", "LP")
        );
        assert_eq!(n.playback, Playback::Playing);
        assert_eq!(
            n.timeline,
            Some(TimelineSample {
                position: 12.5,
                duration: 200.25
            })
        );
    }

    #[test]
    fn music_notification_has_no_position() {
        let t = notified_track(&PLAYERS[1], &info("Paused", &[("Total Time", 180_000.)]));
        assert_eq!(t.duration, Some(180.));
        let n = t.now_playing().unwrap();
        assert_eq!(n.playback, Playback::Paused);
        assert_eq!(n.timeline, None);
    }

    #[test]
    fn stopped_and_empty_notifications_show_nothing() {
        let stopped = notified_track(&PLAYERS[0], &info("Stopped", &[]));
        assert_eq!(stopped.now_playing(), None);
        let empty = notified_track(&PLAYERS[0], &Info::default());
        assert_eq!(empty.now_playing(), None);
    }

    #[test]
    fn a_track_clamps_position_and_rejects_bad_durations() {
        let n = track(Playback::Playing, 300.).now_playing().unwrap();
        assert!((n.timeline.unwrap().position - 200.).abs() < 1e-9);
        for duration in [None, Some(0.), Some(f64::NAN), Some(f64::INFINITY)] {
            let live = Track {
                duration,
                ..track(Playback::Playing, 10.)
            };
            assert_eq!(live.now_playing().unwrap().timeline, None);
        }
    }

    #[test]
    fn maps_player_states() {
        assert_eq!(notified_playback("Playing"), Playback::Playing);
        assert_eq!(notified_playback("Fast Forwarding"), Playback::Playing);
        assert_eq!(notified_playback("?"), Playback::Unknown);
        assert_eq!(scripted_playback(b"kPSP"), Playback::Playing);
        assert_eq!(scripted_playback(b"kPSR"), Playback::Playing);
        assert_eq!(scripted_playback(b"kPSp"), Playback::Paused);
        assert_eq!(scripted_playback(b"kPSS"), Playback::Stopped);
        assert_eq!(scripted_playback(b"????"), Playback::Unknown);
    }

    #[test]
    fn an_event_moves_on_until_the_next_reconcile() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Track(track(Playback::Playing, 10.)));
        let mut tracker = Tracker::default();
        assert!((position(tracker.step(&desk, || start)) - 10.).abs() < 1e-9);
        tracker.event(&Event {
            player: 0,
            at: start + secs(1),
            track: track(Playback::Playing, 50.),
        });
        let shown = position(tracker.step(&desk, || start + secs(3)));
        assert!((shown - 52.).abs() < 1e-9);
        assert_eq!(desk.reads.get(), 1);
    }

    #[test]
    fn reconcile_catches_a_silent_seek_within_its_period() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Track(track(Playback::Playing, 10.)));
        let mut tracker = Tracker::default();
        tracker.step(&desk, || start);
        *desk.read.borrow_mut() = Read::Track(track(Playback::Playing, 120.));
        let before = position(tracker.step(&desk, || start + secs(4)));
        assert!((before - 14.).abs() < 1e-9);
        let after = position(tracker.step(&desk, || start + RECONCILE_PLAYING));
        assert!((after - 120.).abs() < 1e-9);
    }

    #[test]
    fn a_paused_player_is_read_rarely_and_stays_put() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Track(track(Playback::Paused, 10.)));
        let mut tracker = Tracker::default();
        for s in (0..30).step_by(5) {
            let shown = position(tracker.step(&desk, || start + secs(s)));
            assert!((shown - 10.).abs() < 1e-9);
        }
        assert_eq!(desk.reads.get(), 1);
        tracker.step(&desk, || start + RECONCILE_QUIET);
        assert_eq!(desk.reads.get(), 2);
    }

    #[test]
    fn an_event_without_a_position_is_read_at_once() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Track(track(Playback::Playing, 10.)));
        let mut tracker = Tracker::default();
        tracker.step(&desk, || start);
        tracker.event(&Event {
            player: 0,
            at: start,
            track: Track {
                position: None,
                ..track(Playback::Playing, 0.)
            },
        });
        assert!((position(tracker.step(&desk, || start)) - 10.).abs() < 1e-9);
        assert_eq!(desk.reads.get(), 2);
    }

    #[test]
    fn a_closed_player_is_never_read() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Track(track(Playback::Playing, 10.)));
        let mut tracker = Tracker::default();
        assert!(tracker.step(&desk, || start).is_some());
        desk.running.set(false);
        tracker.event(&Event {
            player: 0,
            at: start,
            track: track(Playback::Playing, 10.),
        });
        for s in 1..100 {
            tracker.reconcile_now();
            assert_eq!(tracker.step(&desk, || start + secs(s)), None);
        }
        assert_eq!(desk.reads.get(), 1);
    }

    #[test]
    fn a_denied_player_is_skipped_until_the_retry() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Denied);
        let mut tracker = Tracker::default();
        assert_eq!(tracker.step(&desk, || start), None);
        tracker.event(&Event {
            player: 0,
            at: start,
            track: track(Playback::Playing, 10.),
        });
        tracker.reconcile_now();
        assert_eq!(tracker.step(&desk, || start + secs(599)), None);
        assert_eq!(desk.reads.get(), 1);
        *desk.read.borrow_mut() = Read::Track(track(Playback::Playing, 10.));
        assert!(tracker.step(&desk, || start + DENIED_RETRY).is_some());
    }

    #[test]
    fn a_failed_read_keeps_the_last_event() {
        let start = Instant::now();
        let desk = FakeDesk::new(Read::Failed);
        let mut tracker = Tracker::default();
        assert_eq!(tracker.step(&desk, || start), None);
        tracker.event(&Event {
            player: 0,
            at: start,
            track: track(Playback::Paused, 10.),
        });
        tracker.reconcile_now();
        assert!((position(tracker.step(&desk, || start)) - 10.).abs() < 1e-9);
    }

    #[test]
    fn players_are_read_without_child_processes() {
        let spawners = [
            concat!("std::", "process"),
            concat!("Command", "::new"),
            concat!("osa", "script"),
            concat!("posix_", "spawn"),
            concat!("NS", "Task"),
        ];
        for source in [include_str!("apple.rs"), include_str!("apple/events.rs")] {
            for spawner in spawners {
                assert!(!source.contains(spawner), "{spawner}");
            }
        }
    }
}
