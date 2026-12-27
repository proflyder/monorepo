use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub mod apple;
pub mod station;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Playback {
    #[default]
    Unknown,
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimelineSample {
    pub position: f64,
    pub duration: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playback: Playback,
    pub timeline: Option<TimelineSample>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    position: f64,
    duration: f64,
    received_at: f64,
    correction: f64,
    last_sample: f64,
    active: bool,
    playing: bool,
    known: bool,
    stopped: bool,
    sample: Option<TimelineSample>,
    track: Option<String>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            position: 0.,
            duration: 0.,
            received_at: 0.,
            correction: 0.,
            last_sample: -1.,
            active: false,
            playing: false,
            known: false,
            stopped: false,
            sample: None,
            track: None,
        }
    }
}

impl Timeline {
    #[must_use]
    pub fn position(&self, now: f64) -> f64 {
        if !self.active || self.duration <= 0. {
            return 0.;
        }
        let mut position = self.position;
        if self.known && self.playing {
            let elapsed = (now - self.received_at).max(0.);
            let limit = elapsed * 0.25;
            position += elapsed + self.correction.clamp(-limit, limit);
        }
        position.clamp(0., self.duration)
    }

    #[must_use]
    pub fn progress(&self, now: f64) -> Option<f32> {
        (self.active && self.duration > 0.)
            .then(|| (self.position(now) / self.duration).clamp(0., 1.) as f32)
    }

    pub fn playback(&mut self, state: Playback, now: f64) {
        let playing = state == Playback::Playing;
        let paused = state == Playback::Paused;
        let stopped = state == Playback::Stopped;
        if !playing && !paused && !stopped {
            return;
        }
        if self.known && self.playing == playing && self.stopped == stopped {
            return;
        }
        self.stopped = stopped;
        if paused && self.active {
            self.position = self.position(now);
        }
        if !playing {
            self.correction = 0.;
        }
        if !playing || !self.playing {
            self.received_at = now;
        }
        if stopped {
            self.position = 0.;
            self.duration = 0.;
            self.active = false;
        }
        self.playing = playing;
        self.known = true;
    }

    pub fn sample(&mut self, sample: Option<TimelineSample>, now: f64) {
        let Some(TimelineSample { position, duration }) = sample else {
            self.active = false;
            return;
        };
        if self.stopped || !duration.is_finite() || duration <= 0. || !position.is_finite() {
            self.active = false;
            return;
        }
        let sample = position.clamp(0., duration);
        let current = self.position(now);
        let error = sample - current;
        let continuous = self.active
            && (duration - self.duration).abs() < f64::EPSILON
            && if self.playing {
                (-1.4..=0.6).contains(&error)
            } else {
                (sample - self.last_sample).abs() < f64::EPSILON
                    || (sample - current.floor()).abs() < f64::EPSILON
            };
        self.position = if continuous { current } else { sample };
        self.correction = if continuous && self.playing {
            let whole = if sample.fract() == 0. { 1. } else { 0. };
            error.max((error + whole).min(0.))
        } else {
            0.
        };
        self.last_sample = sample;
        self.duration = duration;
        self.received_at = now;
        self.active = true;
    }

    pub fn update(&mut self, now_playing: Option<&NowPlaying>, now: f64) {
        let Some(n) = now_playing else {
            *self = Self::default();
            return;
        };
        let key = n.key();
        if self.track.as_ref().is_some_and(|t| *t != key) {
            self.active = false;
        }
        self.track = Some(key);
        self.playback(n.playback, now);
        if n.timeline != self.sample {
            self.sample = n.timeline;
            self.sample(n.timeline, now);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrackLine {
    pub song: String,
    pub artist: Option<String>,
}

#[must_use]
pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl NowPlaying {
    #[must_use]
    pub fn new(title: &str, artist: &str, album: &str, playback: Playback) -> Self {
        Self {
            title: clean(title),
            artist: clean(artist),
            album: clean(album),
            playback,
            timeline: None,
        }
    }

    #[must_use]
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.title, self.artist, self.album)
    }

    #[must_use]
    pub fn has_media(&self) -> bool {
        !self.title.is_empty() || !self.artist.is_empty()
    }

    #[must_use]
    pub fn energetic(&self) -> bool {
        matches!(self.playback, Playback::Playing | Playback::Unknown)
    }

    #[must_use]
    pub fn line(&self) -> Option<TrackLine> {
        if !self.has_media() || self.playback == Playback::Stopped {
            return None;
        }
        let song = if self.title.is_empty() {
            self.artist.clone()
        } else {
            self.title.clone()
        };
        let artist =
            (!self.title.is_empty() && !self.artist.is_empty()).then(|| self.artist.clone());
        Some(TrackLine { song, artist })
    }
}

const TICKS_PER_SECOND: f64 = 10_000_000.;
const MAX_PROJECTION_SECS: f64 = 3_600.;

const UNIX_TO_FILETIME_SECS: i64 = 11_644_473_600;

#[must_use]
pub fn filetime_now() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (since.as_secs() as i64 + UNIX_TO_FILETIME_SECS) * 10_000_000
        + i64::from(since.subsec_nanos() / 100)
}

#[must_use]
pub fn project_sample(
    start: i64,
    end: i64,
    position: i64,
    updated: i64,
    now: i64,
    playing: bool,
) -> Option<TimelineSample> {
    let duration = (end - start) as f64 / TICKS_PER_SECOND;
    if duration <= 0. {
        return None;
    }
    let mut position = (position - start) as f64 / TICKS_PER_SECOND;
    if playing && updated > 0 {
        let since = (now - updated) as f64 / TICKS_PER_SECOND;
        if (0.0..MAX_PROJECTION_SECS).contains(&since) {
            position += since;
        }
    }
    Some(TimelineSample {
        position: position.clamp(0., duration),
        duration,
    })
}

#[derive(Default)]
struct Gate {
    idle: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn set(&self, idle: bool) {
        if let Ok(mut now) = self.idle.lock() {
            *now = idle;
            self.changed.notify_all();
        }
    }

    fn pass(&self) -> bool {
        self.idle.lock().is_ok_and(|now| {
            let waits = *now;
            drop(self.changed.wait_while(now, |idle| *idle));
            waits
        })
    }
}

#[derive(Clone, Default)]
pub struct Shared {
    value: Arc<Mutex<Option<NowPlaying>>>,
    gate: Arc<Gate>,
}

impl Shared {
    pub fn set(&self, value: Option<NowPlaying>) {
        if let Ok(mut slot) = self.value.lock() {
            *slot = value.filter(NowPlaying::has_media);
        }
    }

    #[must_use]
    pub fn get(&self) -> Option<NowPlaying> {
        self.value.lock().ok().and_then(|s| s.clone())
    }

    pub fn rest(&self, wait: Duration) {
        std::thread::sleep(wait);
        self.wait_until_drawn();
    }

    pub fn wait_until_drawn(&self) -> bool {
        self.gate.pass()
    }
}

#[must_use]
pub fn pick(candidates: impl IntoIterator<Item = Option<NowPlaying>>) -> Option<NowPlaying> {
    let mut fallback = None;
    for n in candidates.into_iter().flatten() {
        if n.line().is_none() {
            continue;
        }
        if n.playback == Playback::Playing {
            return Some(n);
        }
        fallback = fallback.or(Some(n));
    }
    fallback
}

#[derive(Clone, Default)]
pub struct Sources {
    slots: Vec<Shared>,
    gate: Arc<Gate>,
}

impl Sources {
    pub fn add(&mut self) -> Shared {
        let shared = Shared {
            gate: self.gate.clone(),
            ..Shared::default()
        };
        self.slots.push(shared.clone());
        shared
    }

    pub fn set_idle(&self, idle: bool) {
        self.gate.set(idle);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    #[must_use]
    pub fn get(&self) -> Option<NowPlaying> {
        pick(self.slots.iter().map(Shared::get))
    }
}

#[cfg(windows)]
pub mod gsmtc {
    use super::{NowPlaying, Playback, Shared, TimelineSample};
    use std::time::Duration;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    const POLL: Duration = Duration::from_secs(1);

    fn read(manager: &Manager) -> windows::core::Result<Option<NowPlaying>> {
        let Ok(session) = manager.GetCurrentSession() else {
            return Ok(None);
        };
        let props = session.TryGetMediaPropertiesAsync()?.join()?;
        let playback = match session.GetPlaybackInfo()?.PlaybackStatus()? {
            Status::Playing => Playback::Playing,
            Status::Paused => Playback::Paused,
            Status::Stopped | Status::Closed => Playback::Stopped,
            _ => Playback::Unknown,
        };
        let mut now_playing = NowPlaying::new(
            &props.Title()?.to_string_lossy(),
            &props.Artist()?.to_string_lossy(),
            &props.AlbumTitle()?.to_string_lossy(),
            playback,
        );
        now_playing.timeline = session
            .GetTimelineProperties()
            .ok()
            .and_then(|t| timeline(&t, playback));
        Ok(Some(now_playing))
    }

    fn timeline(
        t: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionTimelineProperties,
        playback: Playback,
    ) -> Option<TimelineSample> {
        let start = t.StartTime().ok()?.Duration;
        let end = t.EndTime().ok()?.Duration;
        let position = t.Position().ok()?.Duration;
        let updated = t.LastUpdatedTime().ok()?.UniversalTime;
        super::project_sample(
            start,
            end,
            position,
            updated,
            super::filetime_now(),
            playback == Playback::Playing,
        )
    }

    pub fn spawn(shared: Shared) {
        std::thread::Builder::new()
            .name("bulb-gsmtc".into())
            .spawn(move || {
                let mut manager = None;
                loop {
                    if manager.is_none() {
                        manager = Manager::RequestAsync().and_then(|op| op.join()).ok();
                    }
                    match manager.as_ref().map(read) {
                        Some(Ok(value)) => shared.set(value),
                        Some(Err(_)) => {
                            shared.set(None);
                            manager = None;
                        }
                        None => shared.set(None),
                    }
                    shared.rest(POLL);
                }
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(position: f64, duration: f64) -> Option<TimelineSample> {
        Some(TimelineSample { position, duration })
    }

    #[test]
    fn gsmtc_sample_projects_from_last_update() {
        let s = 10_000_000;
        let p = project_sample(0, 200 * s, 30 * s, 1_000 * s, 1_004 * s, true).unwrap();
        assert!((p.position - 34.).abs() < 1e-9 && (p.duration - 200.).abs() < 1e-9);
        let p = project_sample(0, 200 * s, 30 * s, 1_000 * s, 1_004 * s, false).unwrap();
        assert!((p.position - 30.).abs() < 1e-9);
        let p = project_sample(5 * s, 105 * s, 15 * s, 0, 9 * s, true).unwrap();
        assert!((p.position - 10.).abs() < 1e-9);
        assert_eq!(project_sample(0, 0, 0, 0, 0, true), None);
    }

    #[test]
    fn polls_wait_while_nothing_is_drawn() {
        let mut sources = Sources::default();
        let shared = sources.add();
        sources.set_idle(true);
        let (sent, polled) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            shared.rest(Duration::ZERO);
            sent.send(()).ok();
        });
        assert!(polled.recv_timeout(Duration::from_millis(100)).is_err());
        sources.set_idle(false);
        assert!(polled.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn a_poll_learns_whether_it_waited_for_drawing() {
        let mut sources = Sources::default();
        let shared = sources.add();
        assert!(!shared.wait_until_drawn());
        sources.set_idle(true);
        let waiting = std::thread::spawn(move || shared.wait_until_drawn());
        std::thread::sleep(Duration::from_millis(100));
        sources.set_idle(false);
        assert!(waiting.join().unwrap());
    }

    #[test]
    fn timeline_interpolates_between_samples() {
        let mut t = Timeline::default();
        assert_eq!(t.progress(0.), None);
        t.playback(Playback::Playing, 0.);
        t.sample(at(30., 200.), 10.);
        assert!((t.position(10.) - 30.).abs() < 1e-9);
        assert!((t.position(12.5) - 32.5).abs() < 1e-9);
        assert!((t.progress(30.).unwrap() - 0.25).abs() < 1e-6);
        t.sample(at(33., 200.), 13.);
        assert!((t.position(13.) - 33.).abs() < 1e-9);
        assert!((t.position(14.) - 34.).abs() < 1e-9);
        assert!((t.position(1_000.) - 200.).abs() < 1e-9);
    }

    #[test]
    fn small_drift_is_smoothed_and_seeks_jump() {
        let mut t = Timeline::default();
        t.playback(Playback::Playing, 0.);
        t.sample(at(10., 100.), 0.);
        t.sample(at(10.5, 100.), 1.);
        assert!((t.position(1.) - 11.).abs() < 1e-9);
        assert!(t.position(3.) < 13. && t.position(3.) >= 12.5);
        t.sample(at(60., 100.), 4.);
        assert!((t.position(4.) - 60.).abs() < 1e-9);
    }

    #[test]
    fn pause_freezes_and_resume_continues() {
        let mut t = Timeline::default();
        t.playback(Playback::Playing, 0.);
        t.sample(at(10., 100.), 0.);
        t.playback(Playback::Paused, 5.);
        assert!((t.position(5.) - 15.).abs() < 1e-9);
        assert!((t.position(50.) - 15.).abs() < 1e-9);
        t.sample(at(15., 100.), 51.);
        assert!((t.position(60.) - 15.).abs() < 1e-9);
        t.playback(Playback::Playing, 60.);
        assert!((t.position(62.) - 17.).abs() < 1e-9);
    }

    #[test]
    fn timeline_hides_without_data_on_stop_and_track_change() {
        let mut t = Timeline::default();
        t.playback(Playback::Playing, 0.);
        t.sample(at(10., 0.), 0.);
        assert_eq!(t.progress(0.), None);
        t.sample(at(10., 100.), 0.);
        assert!(t.progress(0.).is_some());
        t.sample(None, 1.);
        assert_eq!(t.progress(1.), None);
        let mut n = NowPlaying::new("a", "b", "", Playback::Playing);
        n.timeline = at(5., 100.);
        t.update(Some(&n), 2.);
        assert!(t.progress(2.).is_some());
        let mut other = NowPlaying::new("c", "d", "", Playback::Playing);
        other.timeline = None;
        t.update(Some(&other), 3.);
        assert_eq!(t.progress(3.), None);
        n.playback = Playback::Stopped;
        t.update(Some(&n), 4.);
        assert_eq!(t.progress(4.), None);
        t.update(None, 5.);
        assert_eq!(t, Timeline::default());
    }

    #[test]
    fn clean_collapses_whitespace() {
        assert_eq!(clean("  a \n\t b  "), "a b");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn line_follows_the_web_rules() {
        let both = NowPlaying::new("Song", "Band", "LP", Playback::Playing);
        assert_eq!(
            both.line(),
            Some(TrackLine {
                song: "Song".into(),
                artist: Some("Band".into())
            })
        );
        let artist_only = NowPlaying::new("", "Band", "", Playback::Paused);
        assert_eq!(
            artist_only.line(),
            Some(TrackLine {
                song: "Band".into(),
                artist: None
            })
        );
        let title_only = NowPlaying::new("Song", " ", "", Playback::Unknown);
        assert_eq!(title_only.line().unwrap().artist, None);
        assert_eq!(
            NowPlaying::new("Song", "Band", "", Playback::Stopped).line(),
            None
        );
        assert_eq!(
            NowPlaying::new(" ", "", "LP", Playback::Playing).line(),
            None
        );
    }

    #[test]
    fn key_and_energy() {
        let n = NowPlaying::new("a", "b", "c", Playback::Paused);
        assert_eq!(n.key(), "a|b|c");
        assert!(!n.energetic());
        assert!(NowPlaying::new("a", "", "", Playback::Unknown).energetic());
    }

    #[test]
    fn pick_prefers_a_playing_source_then_priority() {
        let local = NowPlaying::new("local", "", "", Playback::Paused);
        let station = NowPlaying::new("station", "", "", Playback::Playing);
        assert_eq!(
            pick([Some(local.clone()), Some(station.clone())])
                .unwrap()
                .title,
            "station"
        );
        let mut both = station.clone();
        both.title = "first".into();
        assert_eq!(pick([Some(both), Some(station)]).unwrap().title, "first");
        let paused_station = NowPlaying::new("station", "", "", Playback::Paused);
        assert_eq!(
            pick([None, Some(local.clone()), Some(paused_station)])
                .unwrap()
                .title,
            "local"
        );
        let stopped = NowPlaying::new("gone", "", "", Playback::Stopped);
        assert_eq!(pick([Some(stopped), Some(local)]).unwrap().title, "local");
        assert_eq!(pick([None, None]), None);
    }

    #[test]
    fn sources_select_across_slots() {
        let mut sources = Sources::default();
        assert!(sources.is_empty() && sources.get().is_none());
        let first = sources.add();
        let second = sources.add();
        first.set(Some(NowPlaying::new("a", "", "", Playback::Paused)));
        second.set(Some(NowPlaying::new("b", "", "", Playback::Playing)));
        assert_eq!(sources.get().unwrap().title, "b");
        second.set(None);
        assert_eq!(sources.get().unwrap().title, "a");
    }

    #[test]
    fn shared_drops_empty_media() {
        let s = Shared::default();
        s.set(Some(NowPlaying::new("", "", "x", Playback::Playing)));
        assert_eq!(s.get(), None);
        s.set(Some(NowPlaying::new("t", "", "", Playback::Playing)));
        assert_eq!(s.get().unwrap().title, "t");
    }
}
