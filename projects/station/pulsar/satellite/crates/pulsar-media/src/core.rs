use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, info, warn};

use pulsar_playback::OutEvent;

use crate::gst::{self, Call};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    Music,
    Announce,
}

impl Channel {
    pub fn index(self) -> usize {
        self as usize
    }

    fn from_index(i: usize) -> Option<Self> {
        match i {
            0 => Some(Self::Music),
            1 => Some(Self::Announce),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayState {
    Idle,
    Loading,
    Playing,
    Paused,
    Error,
}

impl PlayState {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Loading => "LOADING",
            Self::Playing => "PLAYING",
            Self::Paused => "PAUSED",
            Self::Error => "ERROR",
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Loading,
            2 => Self::Playing,
            3 => Self::Paused,
            4 => Self::Error,
            _ => Self::Idle,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct PlayId(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerEvent {
    State(Channel, PlayState),
    MusicStarted { id: PlayId, order: u64 },
    Done { id: PlayId, ok: bool },
}

pub const PLAY_FLAGS: u32 = (1 << 1) | (1 << 4);
const MAX_RETRIES: u32 = 3;
const RETRY_RESET_MS: i64 = 60_000;
const RESOURCE_ERROR_OPEN_READ: i32 = 5;
const RESOURCE_ERROR_READ: i32 = 9;
const RAMP_STEP: f64 = 0.05;
const RAMP_MS: u32 = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GstState {
    Null = 1,
    Paused = 3,
    Playing = 4,
}

#[derive(Debug)]
pub enum Msg {
    Eos,
    Error(ErrorInfo),
    Warning(String),
    Buffering(i32),
    StateChanged { new: i32 },
    ClockLost,
    Other,
}

#[derive(Debug)]
pub struct ErrorInfo {
    pub message: String,
    pub debug: Option<String>,
    pub domain_code: Option<(u32, i32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Timer {
    Retry(Channel),
    Ramp(Channel),
}

impl Timer {
    pub fn tag(self) -> usize {
        match self {
            Self::Retry(ch) => ch.index() * 2,
            Self::Ramp(ch) => ch.index() * 2 + 1,
        }
    }

    fn from_tag(tag: usize) -> Option<Self> {
        let ch = Channel::from_index(tag / 2)?;
        Some(if tag.is_multiple_of(2) {
            Self::Retry(ch)
        } else {
            Self::Ramp(ch)
        })
    }
}

pub fn to_uri(u: &str) -> Cow<'_, str> {
    if u.contains("://") {
        Cow::Borrowed(u)
    } else if u.starts_with('/') {
        Cow::Owned(format!("file://{u}"))
    } else {
        Cow::Borrowed(u)
    }
}

pub fn soup_status(dbg: Option<&str>) -> i32 {
    let Some(dbg) = dbg else { return -1 };
    let Some(p) = dbg.find("), URL: ") else {
        return -1;
    };
    let b = dbg.as_bytes();
    let mut q = p;
    while q > 0 && b[q - 1].is_ascii_digit() {
        q -= 1;
    }
    if q == p || q == 0 || b[q - 1] != b'(' {
        return -1;
    }
    b[q..p].iter().fold(0i32, |n, d| {
        n.saturating_mul(10).saturating_add(i32::from(d - b'0'))
    })
}

pub fn retryable(
    ch: Channel,
    url: &str,
    err: &ErrorInfo,
    resource_quark: impl FnOnce() -> u32,
) -> bool {
    let Some((domain, code)) = err.domain_code else {
        return false;
    };
    if ch != Channel::Music || !(url.starts_with("http://") || url.starts_with("https://")) {
        return false;
    }
    let status = soup_status(err.debug.as_deref());
    if status >= 0 {
        return !(100..500).contains(&status) || status == 408 || status == 429;
    }
    let resource = resource_quark();
    resource != 0
        && domain == resource
        && (code == RESOURCE_ERROR_OPEN_READ || code == RESOURCE_ERROR_READ)
}

pub fn next_retry(retries: u32, started_ms: i64, now_ms: i64) -> Option<(u32, u32)> {
    let retries = if now_ms - started_ms >= RETRY_RESET_MS {
        0
    } else {
        retries
    };
    (retries < MAX_RETRIES).then(|| (retries + 1, 1000 << retries))
}

pub fn clamp_gain(gain: f32) -> f64 {
    let g = f64::from(gain);
    let g = if 0.0 < g { g } else { 0.0 };
    if g < 1.0 { g } else { 1.0 }
}

pub trait Backend: Send {
    fn set_state(&mut self, ch: Channel, s: GstState) -> bool;
    fn set_uri(&mut self, ch: Channel, uri: &str);
    fn set_volume(&mut self, ch: Channel, v: f64);
    fn query_position(&mut self, ch: Channel) -> Option<i64>;
    fn can_seek(&self) -> bool;
    fn seek(&mut self, ch: Channel, pos_ns: i64) -> bool;
    fn resource_error_quark(&self) -> u32;
    fn timeout_add(&mut self, ms: u32, t: Timer) -> u32;
    fn source_remove(&mut self, id: u32);
    fn now_ms(&self) -> i64;
    fn element(&self, ch: Channel) -> *const c_void;
    fn out_begin(&mut self, item: u64, speech_gain: Option<Arc<AtomicU32>>) -> bool;
    fn out_end(&mut self);
    fn out_flush(&mut self);
    fn music_playing(&mut self);
}

pub trait Exec {
    fn invoke(&self, call: Call);
}

impl<T: Exec + ?Sized> Exec for &T {
    fn invoke(&self, call: Call) {
        (**self).invoke(call);
    }
}

struct PendingPlay {
    id: PlayId,
    order: u64,
}

pub struct Shared {
    states: [AtomicU8; 2],
    pending: Mutex<[Option<PendingPlay>; 2]>,
    events: UnboundedSender<PlayerEvent>,
}

impl Shared {
    pub fn new(events: UnboundedSender<PlayerEvent>) -> Self {
        Self {
            states: [AtomicU8::new(0), AtomicU8::new(0)],
            pending: Mutex::new([None, None]),
            events,
        }
    }

    pub fn state(&self, ch: Channel) -> PlayState {
        PlayState::from_u8(self.states[ch.index()].load(Ordering::Relaxed))
    }

    fn send(&self, ev: PlayerEvent) {
        let _ = self.events.send(ev);
    }

    pub fn supersede(&self, ch: Channel, new: Option<PlayId>) {
        let mut p = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let new = new.map(|id| PendingPlay {
            id,
            order: if ch == Channel::Music {
                pulsar_core::audio_start_order()
            } else {
                0
            },
        });
        if let Some(old) = std::mem::replace(&mut p[ch.index()], new) {
            self.send(PlayerEvent::Done {
                id: old.id,
                ok: false,
            });
        }
    }

    pub(crate) fn music_started(&self, id: PlayId) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let event = if let Some(play) = &mut pending[Channel::Music.index()]
            && play.id == id
        {
            play.order = pulsar_core::audio_start_order();
            PlayerEvent::MusicStarted {
                id,
                order: play.order,
            }
        } else {
            PlayerEvent::State(Channel::Music, PlayState::Playing)
        };
        self.states[Channel::Music.index()].store(PlayState::Playing as u8, Ordering::Relaxed);
        self.send(event);
        drop(pending);
    }

    pub fn cancel_music_before(&self, order: u64) -> Option<PlayId> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let music = &mut pending[Channel::Music.index()];
        let id = music.as_ref().filter(|play| play.order < order)?.id;
        *music = None;
        self.send(PlayerEvent::Done { id, ok: false });
        drop(pending);
        Some(id)
    }

    pub fn complete(&self, ch: Channel, id: PlayId, ok: bool) -> bool {
        let mut p = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if p[ch.index()].as_ref().is_none_or(|play| play.id != id) {
            return false;
        }
        p[ch.index()] = None;
        drop(p);
        self.send(PlayerEvent::Done { id, ok });
        true
    }

    pub fn claim_idle(&self, ch: Channel, id: PlayId) -> bool {
        let mut p = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if p[ch.index()].is_some() {
            return false;
        }
        p[ch.index()] = Some(PendingPlay { id, order: 0 });
        true
    }

    pub fn is_pending(&self, ch: Channel, id: PlayId) -> bool {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)[ch.index()]
            .as_ref()
            .is_some_and(|play| play.id == id)
    }
}

struct Chan {
    urls: Vec<String>,
    index: usize,
    item: PlayId,
    active: bool,
    want_play: bool,
    buffering: bool,
    reached_playing: bool,
    music_start_reported: bool,
    out_gen: u64,
    all_ok: bool,
    retries: u32,
    started_ms: i64,
    resume_ns: i64,
    retry_src: u32,
    gain_cur: f64,
    gain_target: f64,
    ramp_src: u32,
    speech_gain: Option<Arc<AtomicU32>>,
}

impl Chan {
    fn new() -> Self {
        Self {
            urls: Vec::new(),
            index: 0,
            item: PlayId(0),
            active: false,
            want_play: false,
            buffering: false,
            reached_playing: false,
            music_start_reported: false,
            out_gen: 0,
            all_ok: true,
            retries: 0,
            started_ms: 0,
            resume_ns: 0,
            retry_src: 0,
            gain_cur: 1.0,
            gain_target: 1.0,
            ramp_src: 0,
            speech_gain: None,
        }
    }
}

pub struct Machine {
    backend: Box<dyn Backend>,
    shared: Arc<Shared>,
    chans: [Chan; 2],
    out_gen: u64,
}

impl Machine {
    pub fn new(backend: Box<dyn Backend>, shared: Arc<Shared>) -> Self {
        Self {
            backend,
            shared,
            chans: [Chan::new(), Chan::new()],
            out_gen: 0,
        }
    }

    fn set_state(&mut self, ch: Channel, s: PlayState) {
        let prev = self.shared.state(ch);
        if prev == s {
            return;
        }
        debug!("player: ch{} {} -> {}", ch.index(), prev.name(), s.name());
        let c = &mut self.chans[ch.index()];
        if ch == Channel::Music && s == PlayState::Playing && !c.music_start_reported {
            c.music_start_reported = true;
            self.shared.music_started(c.item);
        } else {
            self.shared.states[ch.index()].store(s as u8, Ordering::Relaxed);
            self.shared.send(PlayerEvent::State(ch, s));
        }
    }

    fn loading_or_paused(&self, ch: Channel) -> PlayState {
        if self.chans[ch.index()].want_play {
            PlayState::Loading
        } else {
            PlayState::Paused
        }
    }

    fn cancel_retry(&mut self, ch: Channel) {
        let src = std::mem::take(&mut self.chans[ch.index()].retry_src);
        if src != 0 {
            self.backend.source_remove(src);
        }
    }

    fn halt(&mut self, ch: Channel, failed: bool) {
        self.cancel_retry(ch);
        self.backend.set_state(ch, GstState::Null);
        if ch == Channel::Announce {
            self.backend.out_flush();
        }
        let c = &mut self.chans[ch.index()];
        c.out_gen = 0;
        c.active = false;
        c.buffering = false;
        c.urls.clear();
        if failed {
            self.set_state(ch, PlayState::Error);
        }
        self.set_state(ch, PlayState::Idle);
    }

    fn finish(&mut self, ch: Channel, ok: bool) {
        self.halt(ch, !ok);
        let item = self.chans[ch.index()].item;
        self.shared.complete(ch, item, ok);
    }

    fn start_current(&mut self, ch: Channel) {
        let c = &self.chans[ch.index()];
        let uri = to_uri(&c.urls[c.index]).into_owned();
        info!(
            "player: ch{} play [{}/{}] {uri}",
            ch.index(),
            c.index + 1,
            c.urls.len()
        );
        self.backend.set_state(ch, GstState::Null);
        if ch == Channel::Announce {
            self.backend.out_flush();
        }
        self.backend.set_uri(ch, &uri);
        if ch == Channel::Announce {
            self.out_gen += 1;
            let item = self.out_gen;
            self.chans[ch.index()].out_gen = item;
            let speech_gain = self.chans[ch.index()].speech_gain.clone();
            if !self.backend.out_begin(item, speech_gain) {
                error!("player: ch{} no output for {uri}", ch.index());
                self.advance(ch, false);
                return;
            }
        }
        let now = self.backend.now_ms();
        let c = &mut self.chans[ch.index()];
        c.buffering = false;
        c.reached_playing = false;
        c.started_ms = now;
        let want = c.want_play;
        self.set_state(ch, self.loading_or_paused(ch));
        let target = if want {
            GstState::Playing
        } else {
            GstState::Paused
        };
        if !self.backend.set_state(ch, target) {
            error!("player: ch{} set_state failed for {uri}", ch.index());
            self.advance(ch, false);
        }
    }

    fn advance(&mut self, ch: Channel, ok: bool) {
        let c = &mut self.chans[ch.index()];
        c.all_ok = c.all_ok && ok;
        c.retries = 0;
        c.resume_ns = 0;
        if c.index + 1 < c.urls.len() {
            c.index += 1;
            self.start_current(ch);
        } else {
            let all_ok = c.all_ok;
            self.finish(ch, all_ok);
        }
    }

    fn schedule_retry(&mut self, ch: Channel) -> bool {
        let now = self.backend.now_ms();
        let c = &mut self.chans[ch.index()];
        let Some((retries, delay)) = next_retry(c.retries, c.started_ms, now) else {
            return false;
        };
        c.retries = retries;
        warn!(
            "player: ch{} network failure, retry {retries}/{MAX_RETRIES} in {delay} ms",
            ch.index()
        );
        if let Some(pos) = self.backend.query_position(ch)
            && pos > 0
        {
            self.chans[ch.index()].resume_ns = pos;
        }
        self.backend.set_state(ch, GstState::Null);
        let c = &mut self.chans[ch.index()];
        c.buffering = false;
        c.reached_playing = false;
        self.set_state(ch, self.loading_or_paused(ch));
        self.chans[ch.index()].retry_src = self.backend.timeout_add(delay, Timer::Retry(ch));
        true
    }

    fn retry_tick(&mut self, ch: Channel) {
        let c = &mut self.chans[ch.index()];
        c.retry_src = 0;
        if c.active {
            self.start_current(ch);
        }
    }

    fn apply_target_state(&mut self, ch: Channel) {
        let c = &self.chans[ch.index()];
        if !c.active {
            return;
        }
        if c.retry_src != 0 {
            self.set_state(ch, self.loading_or_paused(ch));
            return;
        }
        let (want, buffering, reached) = (c.want_play, c.buffering, c.reached_playing);
        let st = if want && !buffering {
            GstState::Playing
        } else {
            GstState::Paused
        };
        self.backend.set_state(ch, st);
        if !want {
            self.set_state(ch, PlayState::Paused);
        } else if buffering || !reached {
            self.set_state(ch, PlayState::Loading);
        }
    }

    fn handle_message(&mut self, ch: Channel, msg: Msg) {
        if !self.chans[ch.index()].active {
            return;
        }
        let i = ch.index();
        match msg {
            Msg::Eos => {
                info!("player: ch{i} EOS");
                if ch == Channel::Announce {
                    self.backend.set_state(ch, GstState::Null);
                    self.backend.out_end();
                } else {
                    self.advance(ch, true);
                }
            }
            Msg::Error(err) => {
                error!(
                    "player: ch{i} error: {} ({})",
                    err.message,
                    err.debug.as_deref().unwrap_or("")
                );
                let c = &self.chans[i];
                let backend = &self.backend;
                let retry = retryable(ch, &c.urls[c.index], &err, || {
                    backend.resource_error_quark()
                });
                if !retry || !self.schedule_retry(ch) {
                    self.advance(ch, false);
                }
            }
            Msg::Warning(message) => warn!("player: ch{i} warning: {message}"),
            Msg::Buffering(_) if ch == Channel::Announce => {}
            Msg::Buffering(pct) => {
                let buf = pct < 100;
                if buf != self.chans[i].buffering {
                    debug!("player: ch{i} buffering {pct}%");
                    self.chans[i].buffering = buf;
                    self.apply_target_state(ch);
                }
            }
            Msg::StateChanged { new } => {
                if self.chans[i].resume_ns > 0
                    && new >= GstState::Paused as i32
                    && self.backend.can_seek()
                {
                    let pos = std::mem::take(&mut self.chans[i].resume_ns);
                    let sought = self.backend.seek(ch, pos);
                    info!(
                        "player: ch{i} {} at {} ms",
                        if sought {
                            "resumed"
                        } else {
                            "cannot seek, restarted"
                        },
                        pos / 1_000_000
                    );
                }
                if new == GstState::Playing as i32 && ch == Channel::Music {
                    self.backend.music_playing();
                    let c = &mut self.chans[i];
                    c.reached_playing = true;
                    if c.want_play && !c.buffering {
                        self.set_state(ch, PlayState::Playing);
                    }
                }
            }
            Msg::ClockLost => {
                self.backend.set_state(ch, GstState::Paused);
                self.apply_target_state(ch);
            }
            Msg::Other => {}
        }
    }

    fn on_out(&mut self, ev: OutEvent) {
        let ch = Channel::Announce;
        let (OutEvent::Started(item) | OutEvent::PlayedOut(item) | OutEvent::Failed(item)) = ev;
        let c = &mut self.chans[ch.index()];
        if !c.active || item != c.out_gen {
            return;
        }
        match ev {
            OutEvent::Started(_) => {
                c.reached_playing = true;
                if c.want_play {
                    self.set_state(ch, PlayState::Playing);
                }
            }
            OutEvent::PlayedOut(_) => {
                c.out_gen = 0;
                info!("player: ch{} played out", ch.index());
                self.advance(ch, true);
            }
            OutEvent::Failed(_) => {
                c.out_gen = 0;
                self.advance(ch, false);
            }
        }
    }

    fn ramp_tick(&mut self, ch: Channel) -> bool {
        let c = &mut self.chans[ch.index()];
        let d = c.gain_target - c.gain_cur;
        if d.abs() <= RAMP_STEP {
            c.gain_cur = c.gain_target;
        } else {
            c.gain_cur += if d > 0.0 { RAMP_STEP } else { -RAMP_STEP };
        }
        let cur = c.gain_cur;
        let done = c.gain_cur == c.gain_target;
        self.backend.set_volume(ch, cur);
        if done {
            self.chans[ch.index()].ramp_src = 0;
        }
        !done
    }

    fn on_timer(&mut self, t: Timer) -> bool {
        match t {
            Timer::Retry(ch) => {
                self.retry_tick(ch);
                false
            }
            Timer::Ramp(ch) => self.ramp_tick(ch),
        }
    }

    pub fn play(
        &mut self,
        ch: Channel,
        id: PlayId,
        urls: Vec<String>,
        speech_gain: Option<Arc<AtomicU32>>,
    ) {
        self.chans[ch.index()].speech_gain = speech_gain;
        if urls.is_empty() {
            self.halt(ch, true);
            self.shared.complete(ch, id, false);
            return;
        }
        self.cancel_retry(ch);
        let c = &mut self.chans[ch.index()];
        c.urls = urls;
        c.index = 0;
        c.item = id;
        c.active = true;
        c.want_play = true;
        c.music_start_reported = false;
        c.all_ok = true;
        c.retries = 0;
        c.resume_ns = 0;
        self.start_current(ch);
    }

    pub fn pause(&mut self, ch: Channel) {
        let c = &mut self.chans[ch.index()];
        if ch == Channel::Announce || !c.active || !c.want_play {
            return;
        }
        c.want_play = false;
        self.apply_target_state(ch);
    }

    pub fn resume(&mut self, ch: Channel) {
        let c = &mut self.chans[ch.index()];
        if ch == Channel::Announce || !c.active || c.want_play {
            return;
        }
        c.want_play = true;
        c.music_start_reported = false;
        self.apply_target_state(ch);
    }

    pub fn stop_item(&mut self, ch: Channel, id: PlayId) {
        if self.chans[ch.index()].item == id {
            self.stop(ch);
        }
    }

    pub fn is_pending(&self, ch: Channel, id: PlayId) -> bool {
        self.shared.is_pending(ch, id)
    }

    pub fn stop(&mut self, ch: Channel) {
        if !self.chans[ch.index()].active {
            return;
        }
        info!("player: ch{} stop", ch.index());
        self.halt(ch, false);
    }

    pub fn set_gain(&mut self, ch: Channel, gain: f64) {
        let c = &mut self.chans[ch.index()];
        c.gain_target = gain;
        if !c.active {
            let src = std::mem::take(&mut c.ramp_src);
            c.gain_cur = gain;
            if src != 0 {
                self.backend.source_remove(src);
            }
            self.backend.set_volume(ch, gain);
            return;
        }
        if c.ramp_src == 0 {
            self.chans[ch.index()].ramp_src = self.backend.timeout_add(RAMP_MS, Timer::Ramp(ch));
        }
    }

    pub fn teardown(&mut self) {
        for ch in [Channel::Music, Channel::Announce] {
            let src = std::mem::take(&mut self.chans[ch.index()].ramp_src);
            if src != 0 {
                self.backend.source_remove(src);
            }
            self.cancel_retry(ch);
        }
    }
}

thread_local! {
    pub static MACHINE: RefCell<Option<Machine>> = const { RefCell::new(None) };
}

pub fn with_machine<R>(f: impl FnOnce(&mut Machine) -> R) -> Option<R> {
    MACHINE.with_borrow_mut(|m| m.as_mut().map(f))
}

pub fn on_bus(tag: usize, msg: &gst::Message) {
    let Some(ch) = Channel::from_index(tag) else {
        return;
    };
    with_machine(|m| {
        if m.chans[ch.index()].active {
            let msg = msg.parse(m.backend.element(ch));
            m.handle_message(ch, msg);
        }
    });
}

pub fn on_out(ev: OutEvent) {
    with_machine(|m| m.on_out(ev));
}

pub fn on_timer(tag: usize) -> bool {
    Timer::from_tag(tag)
        .and_then(|t| with_machine(|m| m.on_timer(t)))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::rc::Rc;

    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;
    use crate::player::PlayerHandle;

    use Channel::{Announce, Music};
    use PlayState::{Error as Failed, Idle, Loading, Paused, Playing};
    use PlayerEvent::{Done, MusicStarted, State};

    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        }
        out
    }

    #[test]
    fn to_uri_matches_cxx() {
        let golden = include_str!("../tests/golden/to_uri.txt");
        let mut n = 0;
        for line in golden.lines() {
            let (input, want) = line.split_once('\t').unwrap();
            assert_eq!(to_uri(&unescape(input)), unescape(want), "{line}");
            n += 1;
        }
        assert_eq!(n, 12);
    }

    #[test]
    fn soup_status_matches_cxx() {
        let golden = include_str!("../tests/golden/soup_status.txt");
        let mut n = 0;
        for line in golden.lines() {
            let (want, input) = line.split_once('\t').unwrap();
            let input = (input != "<null>").then(|| unescape(input));
            assert_eq!(
                soup_status(input.as_deref()),
                want.parse::<i32>().unwrap(),
                "{line}"
            );
            n += 1;
        }
        assert_eq!(n, 25);
    }

    fn err(debug: Option<&str>, domain_code: Option<(u32, i32)>) -> ErrorInfo {
        ErrorInfo {
            message: "x".into(),
            debug: debug.map(str::to_owned),
            domain_code,
        }
    }

    #[test]
    fn retryable_cases() {
        let q = || 7;
        let status =
            |s: i32| format!("Reason ({s}), URL: http://192.168.1.50/a, Redirect to: (NULL)");
        let http = "http://192.168.1.50/a.mp3";
        for (s, want) in [
            (0, true),
            (2, true),
            (7, true),
            (99, true),
            (100, false),
            (200, false),
            (403, false),
            (404, false),
            (408, true),
            (429, true),
            (499, false),
            (500, true),
            (503, true),
        ] {
            let e = err(Some(&status(s)), Some((7, 1)));
            assert_eq!(retryable(Music, http, &e, q), want, "status {s}");
            assert_eq!(
                retryable(Music, "https://example.com/a.mp3", &e, q),
                want,
                "https status {s}"
            );
            assert!(!retryable(Announce, http, &e, q), "announce status {s}");
        }
        assert!(retryable(Music, http, &err(None, Some((7, 5))), q));
        assert!(retryable(
            Music,
            http,
            &err(Some("no status"), Some((7, 9))),
            q
        ));
        assert!(!retryable(Music, http, &err(None, Some((7, 1))), q));
        assert!(!retryable(Music, http, &err(None, Some((8, 5))), q));
        assert!(!retryable(Music, http, &err(None, Some((0, 5))), || 0));
        let e500 = err(Some(&status(500)), Some((7, 5)));
        assert!(!retryable(Music, "/data/a.mp3", &e500, q));
        assert!(!retryable(Music, "file:///data/a.mp3", &e500, q));
        assert!(!retryable(Music, "HTTP://x/a.mp3", &e500, q));
        assert!(!retryable(Music, http, &err(Some(&status(500)), None), q));
        assert!(retryable(Music, http, &e500, || unreachable!()));
    }

    #[test]
    fn backoff_doubles_and_resets_after_a_minute() {
        assert_eq!(next_retry(0, 0, 10), Some((1, 1000)));
        assert_eq!(next_retry(1, 0, 10), Some((2, 2000)));
        assert_eq!(next_retry(2, 0, 10), Some((3, 4000)));
        assert_eq!(next_retry(3, 0, 10), None);
        assert_eq!(next_retry(3, 0, 59_999), None);
        assert_eq!(next_retry(3, 0, 60_000), Some((1, 1000)));
        assert_eq!(next_retry(2, 1_000, 61_000), Some((1, 1000)));
    }

    #[test]
    fn gain_is_clamped_like_cxx() {
        assert_eq!(clamp_gain(0.3), f64::from(0.3f32));
        assert_eq!(clamp_gain(-1.0), 0.0);
        assert_eq!(clamp_gain(2.0), 1.0);
        assert_eq!(clamp_gain(f32::NAN), 0.0);
        assert_eq!(clamp_gain(f32::INFINITY), 1.0);
    }

    #[test]
    fn timer_tags_round_trip() {
        for t in [
            Timer::Retry(Music),
            Timer::Ramp(Music),
            Timer::Retry(Announce),
            Timer::Ramp(Announce),
        ] {
            assert_eq!(Timer::from_tag(t.tag()), Some(t));
        }
        assert_eq!(Timer::from_tag(4), None);
    }

    #[derive(Default)]
    struct Fake {
        speech_gain: Option<Arc<AtomicU32>>,
        calls: Vec<String>,
        timers: Vec<(u32, u32, Timer)>,
        next_src: u32,
        now: i64,
        fail_next_start: bool,
        position: Option<i64>,
        seek_ok: bool,
    }

    struct FakeBackend(Arc<Mutex<Fake>>);

    impl FakeBackend {
        fn log(&self, s: String) {
            self.0.lock().unwrap().calls.push(s);
        }
    }

    impl Backend for FakeBackend {
        fn set_state(&mut self, ch: Channel, s: GstState) -> bool {
            self.log(format!("ch{} {s:?}", ch.index()));
            let mut f = self.0.lock().unwrap();
            !(s != GstState::Null && std::mem::take(&mut f.fail_next_start))
        }
        fn music_playing(&mut self) {}
        fn set_uri(&mut self, ch: Channel, uri: &str) {
            self.log(format!("ch{} uri {uri}", ch.index()));
        }
        fn set_volume(&mut self, ch: Channel, v: f64) {
            self.log(format!("ch{} volume {v}", ch.index()));
        }
        fn query_position(&mut self, ch: Channel) -> Option<i64> {
            self.log(format!("ch{} position", ch.index()));
            self.0.lock().unwrap().position
        }
        fn can_seek(&self) -> bool {
            true
        }
        fn seek(&mut self, ch: Channel, pos_ns: i64) -> bool {
            self.log(format!("ch{} seek {pos_ns}", ch.index()));
            self.0.lock().unwrap().seek_ok
        }
        fn resource_error_quark(&self) -> u32 {
            7
        }
        fn timeout_add(&mut self, ms: u32, t: Timer) -> u32 {
            let mut f = self.0.lock().unwrap();
            f.next_src += 1;
            let id = f.next_src;
            f.timers.push((id, ms, t));
            id
        }
        fn source_remove(&mut self, id: u32) {
            let mut f = self.0.lock().unwrap();
            let n = f.timers.len();
            f.timers.retain(|&(i, _, _)| i != id);
            assert_eq!(f.timers.len() + 1, n, "removed an unknown source {id}");
        }
        fn now_ms(&self) -> i64 {
            self.0.lock().unwrap().now
        }
        fn element(&self, _: Channel) -> *const c_void {
            std::ptr::null()
        }
        fn out_begin(&mut self, item: u64, speech_gain: Option<Arc<AtomicU32>>) -> bool {
            self.0.lock().unwrap().speech_gain = speech_gain;
            self.log(format!("out begin {item}"));
            true
        }
        fn out_end(&mut self) {
            self.log("out end".into());
        }
        fn out_flush(&mut self) {
            self.log("out flush".into());
        }
    }

    struct QueueExec(Rc<RefCell<VecDeque<Call>>>);

    impl Exec for QueueExec {
        fn invoke(&self, call: Call) {
            self.0.borrow_mut().push_back(call);
        }
    }

    struct Rig {
        h: PlayerHandle,
        rx: UnboundedReceiver<PlayerEvent>,
        queue: Rc<RefCell<VecDeque<Call>>>,
        fake: Arc<Mutex<Fake>>,
    }

    impl Rig {
        fn new() -> Self {
            let (tx, rx) = unbounded_channel();
            let shared = Arc::new(Shared::new(tx));
            let fake = Arc::new(Mutex::new(Fake::default()));
            MACHINE.set(Some(Machine::new(
                Box::new(FakeBackend(Arc::clone(&fake))),
                Arc::clone(&shared),
            )));
            let queue = Rc::new(RefCell::new(VecDeque::new()));
            let h = PlayerHandle::new(shared, Some(Box::new(QueueExec(Rc::clone(&queue)))));
            Self { h, rx, queue, fake }
        }

        fn pump(&self) {
            loop {
                let call = self.queue.borrow_mut().pop_front();
                match call {
                    Some(call) => call(),
                    None => break,
                }
            }
        }

        fn msg(&self, ch: Channel, m: Msg) {
            with_machine(|mm| mm.handle_message(ch, m));
        }

        fn state_changed(&self, ch: Channel, s: GstState) {
            self.msg(ch, Msg::StateChanged { new: s as i32 });
        }

        fn out(&self, ev: OutEvent) {
            with_machine(|m| m.on_out(ev));
        }

        fn events(&mut self) -> Vec<PlayerEvent> {
            let mut v = Vec::new();
            while let Ok(e) = self.rx.try_recv() {
                v.push(e);
            }
            v
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.fake.lock().unwrap().calls)
        }

        fn timers(&self) -> Vec<(u32, Timer)> {
            let f = self.fake.lock().unwrap();
            f.timers.iter().map(|&(_, ms, t)| (ms, t)).collect()
        }

        fn fire(&self, t: Timer) -> bool {
            let entry = {
                let mut f = self.fake.lock().unwrap();
                let i = f
                    .timers
                    .iter()
                    .position(|&(_, _, x)| x == t)
                    .expect("timer armed");
                f.timers.remove(i)
            };
            let keep = with_machine(|m| m.on_timer(t)).unwrap();
            if keep {
                self.fake.lock().unwrap().timers.push(entry);
            }
            keep
        }

        fn now(&self, ms: i64) {
            self.fake.lock().unwrap().now = ms;
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            MACHINE.take();
        }
    }

    fn urls(u: &[&str]) -> Vec<String> {
        u.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn plays_to_eos_with_states_before_done() {
        let mut r = Rig::new();
        r.h.set_channel_gain(Music, 0.3);
        let id = r.h.play(Music, urls(&["/a.mp3"]));
        assert_eq!(id, PlayId(1));
        assert_eq!(r.h.state(Music), Idle);
        assert!(r.events().is_empty());
        r.pump();
        assert_eq!(
            r.calls(),
            [
                "ch0 volume 0.30000001192092896",
                "ch0 Null",
                "ch0 uri file:///a.mp3",
                "ch0 Playing"
            ]
        );
        assert_eq!(r.events(), [State(Music, Loading)]);
        assert_eq!(r.h.state(Music), Loading);
        r.state_changed(Music, GstState::Paused);
        assert!(r.events().is_empty());
        let other_audio = pulsar_core::audio_start_order();
        r.state_changed(Music, GstState::Playing);
        assert!(matches!(
            r.events().as_slice(),
            [MusicStarted { id: started, order }] if *started == id && *order > other_audio
        ));
        assert_eq!(r.h.state(Music), Playing);
        r.msg(Music, Msg::Eos);
        assert_eq!(r.calls(), ["ch0 Null"]);
        assert_eq!(r.events(), [State(Music, Idle), Done { id, ok: true }]);
        r.msg(Music, Msg::Eos);
        assert!(r.events().is_empty());
    }

    #[test]
    fn bluetooth_takeover_keeps_newer_playing_even_if_its_event_is_unread() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.events();
        r.calls();
        let other = pulsar_core::audio_start_order();
        r.state_changed(Music, GstState::Playing);

        assert_eq!(r.h.stop_music_before(other), None);
        r.pump();
        assert_eq!(r.h.state(Music), Playing);
        assert!(r.calls().is_empty());
        assert!(matches!(
            r.events().as_slice(),
            [MusicStarted { id: started, order }] if *started == id && *order > other
        ));
        assert_eq!(r.h.stop_music_before(other), None);

        let newer = pulsar_core::audio_start_order();
        assert_eq!(r.h.stop_music_before(newer), Some(id));
        r.pump();
        assert_eq!(r.events(), [Done { id, ok: false }, State(Music, Idle)]);
    }

    #[test]
    fn bluetooth_takeover_compares_the_replacement_request_until_playing() {
        let mut r = Rig::new();
        let old = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        let other = pulsar_core::audio_start_order();
        let new = r.h.play(Music, urls(&["/b.mp3"]));

        assert_eq!(r.h.state(Music), Playing);
        assert_eq!(r.h.stop_music_before(other), None);
        assert_eq!(r.events(), [Done { id: old, ok: false }]);
        r.pump();
        assert_eq!(r.events(), [State(Music, Loading)]);

        let newer = pulsar_core::audio_start_order();
        assert_eq!(r.h.stop_music_before(newer), Some(new));
        r.state_changed(Music, GstState::Playing);
        r.pump();
        assert_eq!(
            r.events(),
            [
                Done { id: new, ok: false },
                State(Music, Playing),
                State(Music, Idle),
            ]
        );
    }

    #[test]
    fn music_failing_before_playing_never_claims_the_audio_output() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["/missing.mp3"]));
        r.pump();
        r.msg(Music, Msg::Error(err(None, None)));
        assert_eq!(
            r.events(),
            [
                State(Music, Loading),
                State(Music, Failed),
                State(Music, Idle),
                Done { id, ok: false }
            ]
        );
    }

    #[test]
    fn failed_item_continues_the_list_and_fails_it() {
        let mut r = Rig::new();
        let id =
            r.h.play(Announce, urls(&["/a.wav", "http://192.168.1.50/b.flac"]));
        r.pump();
        assert_eq!(
            r.calls(),
            [
                "ch1 Null",
                "out flush",
                "ch1 uri file:///a.wav",
                "out begin 1",
                "ch1 Playing"
            ]
        );
        r.state_changed(Announce, GstState::Playing);
        r.out(OutEvent::Started(1));
        r.msg(Announce, Msg::Eos);
        assert_eq!(r.calls(), ["ch1 Null", "out end"]);
        assert_eq!(
            r.events(),
            [State(Announce, Loading), State(Announce, Playing)]
        );
        r.out(OutEvent::PlayedOut(1));
        assert_eq!(
            r.calls(),
            [
                "ch1 Null",
                "out flush",
                "ch1 uri http://192.168.1.50/b.flac",
                "out begin 2",
                "ch1 Playing"
            ]
        );
        assert_eq!(r.events(), [State(Announce, Loading)]);
        r.msg(
            Announce,
            Msg::Error(err(
                Some("Internal Server Error (500), URL: x"),
                Some((7, 5)),
            )),
        );
        assert_eq!(r.calls(), ["ch1 Null", "out flush"]);
        assert!(r.timers().is_empty());
        assert_eq!(
            r.events(),
            [
                State(Announce, Failed),
                State(Announce, Idle),
                Done { id, ok: false }
            ]
        );
    }

    #[test]
    fn announce_ignores_buffering_and_output_events_of_replaced_items() {
        let mut r = Rig::new();
        let a = r.h.play(Announce, urls(&["http://192.168.1.50/a.flac"]));
        r.pump();
        r.calls();
        r.msg(Announce, Msg::Buffering(10));
        r.state_changed(Announce, GstState::Playing);
        assert!(r.calls().is_empty());
        assert_eq!(r.events(), [State(Announce, Loading)]);
        let b = r.h.play(Announce, urls(&["/b.wav"]));
        r.pump();
        assert_eq!(r.events(), [Done { id: a, ok: false }]);
        r.calls();
        r.out(OutEvent::Started(1));
        r.out(OutEvent::PlayedOut(1));
        assert!(r.calls().is_empty());
        assert!(r.events().is_empty());
        r.out(OutEvent::Started(2));
        assert_eq!(r.events(), [State(Announce, Playing)]);
        r.out(OutEvent::Failed(2));
        assert_eq!(
            r.events(),
            [
                State(Announce, Failed),
                State(Announce, Idle),
                Done { id: b, ok: false }
            ]
        );
        r.out(OutEvent::PlayedOut(2));
        assert!(r.events().is_empty());
    }

    #[test]
    fn announce_ignores_pause_and_resume() {
        let mut r = Rig::new();
        r.h.play(Announce, urls(&["http://192.168.1.50/a.flac"]));
        r.pump();
        r.msg(Announce, Msg::Eos);
        r.calls();
        r.events();
        r.h.pause(Announce);
        r.h.resume(Announce);
        r.pump();
        assert!(r.calls().is_empty());
        assert!(r.events().is_empty());
    }

    #[test]
    fn replacing_play_delivers_false_once_before_the_new_list_reports() {
        let mut r = Rig::new();
        let a = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        let b = r.h.play(Music, urls(&["/b.mp3"]));
        assert_eq!(b, PlayId(2));
        assert_eq!(r.events(), [Done { id: a, ok: false }]);
        assert_eq!(r.h.state(Music), Playing);
        r.pump();
        assert_eq!(r.events(), [State(Music, Loading)]);
        r.state_changed(Music, GstState::Playing);
        r.msg(Music, Msg::Eos);
        assert!(matches!(
            r.events().as_slice(),
            [
                MusicStarted { id: started, .. },
                State(Music, Idle),
                Done { id: ended, ok: true }
            ] if *started == b && *ended == b
        ));
    }

    #[test]
    fn list_finished_after_its_replacement_was_requested_is_not_reported_again() {
        let mut r = Rig::new();
        let a = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        let b = r.h.play(Music, urls(&["/b.mp3"]));
        r.msg(Music, Msg::Eos);
        r.pump();
        assert_eq!(
            r.events(),
            [
                State(Music, Loading),
                Done { id: a, ok: false },
                State(Music, Idle),
                State(Music, Loading)
            ]
        );
        r.msg(Music, Msg::Eos);
        assert_eq!(r.events(), [State(Music, Idle), Done { id: b, ok: true }]);
    }

    #[test]
    fn stop_delivers_false_once() {
        let mut r = Rig::new();
        r.h.stop(Music);
        r.pump();
        assert!(r.events().is_empty());
        let a = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        r.calls();
        r.h.stop(Music);
        assert_eq!(r.events(), [Done { id: a, ok: false }]);
        assert_eq!(r.h.state(Music), Playing);
        r.pump();
        assert_eq!(r.calls(), ["ch0 Null"]);
        assert_eq!(r.events(), [State(Music, Idle)]);
        r.h.stop(Music);
        r.pump();
        assert!(r.events().is_empty());
        assert!(r.calls().is_empty());
    }

    #[test]
    fn empty_list_reports_error_then_idle() {
        let mut r = Rig::new();
        let id = r.h.play(Announce, Vec::new());
        r.pump();
        assert_eq!(
            r.events(),
            [
                State(Announce, Failed),
                State(Announce, Idle),
                Done { id, ok: false }
            ]
        );
    }

    #[test]
    fn pause_and_resume() {
        let mut r = Rig::new();
        r.h.pause(Music);
        r.h.resume(Music);
        r.pump();
        assert!(r.events().is_empty());
        assert!(r.calls().is_empty());
        let id = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        r.calls();
        r.h.pause(Music);
        r.pump();
        assert_eq!(r.calls(), ["ch0 Paused"]);
        assert_eq!(r.events(), [State(Music, Paused)]);
        r.h.pause(Music);
        r.pump();
        assert!(r.calls().is_empty());
        let other = pulsar_core::audio_start_order();
        r.h.resume(Music);
        r.pump();
        assert_eq!(r.calls(), ["ch0 Playing"]);
        assert!(r.events().is_empty());
        assert_eq!(r.h.state(Music), Paused);
        r.state_changed(Music, GstState::Playing);
        assert_eq!(r.h.stop_music_before(other), None);
        assert!(matches!(
            r.events().as_slice(),
            [MusicStarted { id: resumed, order }] if *resumed == id && *order > other
        ));
    }

    #[test]
    fn bluetooth_is_not_preempted_by_resume_queued_after_stop() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.h.pause(Music);
        r.pump();
        r.events();
        r.calls();

        r.h.stop(Music);
        assert_eq!(r.h.state(Music), Paused);
        r.h.resume(Music);
        r.pump();
        r.state_changed(Music, GstState::Playing);
        assert_eq!(r.calls(), ["ch0 Null"]);
        assert_eq!(r.events(), [Done { id, ok: false }, State(Music, Idle)]);
    }

    #[test]
    fn paused_list_starts_its_next_item_paused() {
        let mut r = Rig::new();
        r.h.play(Music, urls(&["/a.mp3", "/b.mp3"]));
        r.pump();
        r.h.pause(Music);
        r.pump();
        r.msg(Music, Msg::Eos);
        assert_eq!(r.events(), [State(Music, Loading), State(Music, Paused)]);
        assert_eq!(
            r.calls(),
            [
                "ch0 Null",
                "ch0 uri file:///a.mp3",
                "ch0 Playing",
                "ch0 Paused",
                "ch0 Null",
                "ch0 uri file:///b.mp3",
                "ch0 Paused"
            ]
        );
    }

    #[test]
    fn buffering_holds_the_pipeline_and_reports_loading() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["http://192.168.1.50/a.mp3"]));
        r.pump();
        r.calls();
        r.msg(Music, Msg::Buffering(10));
        assert_eq!(r.calls(), ["ch0 Paused"]);
        r.msg(Music, Msg::Buffering(50));
        assert!(r.calls().is_empty());
        r.msg(Music, Msg::Buffering(100));
        assert_eq!(r.calls(), ["ch0 Playing"]);
        r.state_changed(Music, GstState::Playing);
        assert!(matches!(
            r.events().as_slice(),
            [State(Music, Loading), MusicStarted { id: started, .. }] if *started == id
        ));
        r.msg(Music, Msg::Buffering(20));
        assert_eq!(r.calls(), ["ch0 Paused"]);
        assert_eq!(r.events(), [State(Music, Loading)]);
        r.msg(Music, Msg::Buffering(100));
        assert_eq!(r.calls(), ["ch0 Playing"]);
        assert!(r.events().is_empty());
        r.state_changed(Music, GstState::Playing);
        assert_eq!(r.events(), [State(Music, Playing)]);
    }

    #[test]
    fn network_failure_retries_at_the_position_reached() {
        let mut r = Rig::new();
        let url = "http://192.168.1.50/a.mp3";
        let e500 = || {
            Msg::Error(err(
                Some("Internal Server Error (500), URL: x"),
                Some((7, 5)),
            ))
        };
        let id = r.h.play(Music, urls(&[url]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        r.calls();
        r.fake.lock().unwrap().position = Some(5_000_000_000);
        r.fake.lock().unwrap().seek_ok = true;
        r.now(10_000);
        r.msg(Music, e500());
        assert_eq!(r.calls(), ["ch0 position", "ch0 Null"]);
        assert_eq!(r.events(), [State(Music, Loading)]);
        assert_eq!(r.timers(), [(1000, Timer::Retry(Music))]);
        assert!(!r.fire(Timer::Retry(Music)));
        assert_eq!(
            r.calls(),
            ["ch0 Null", format!("ch0 uri {url}").as_str(), "ch0 Playing"]
        );
        r.state_changed(Music, GstState::Paused);
        assert_eq!(r.calls(), ["ch0 seek 5000000000"]);
        r.state_changed(Music, GstState::Playing);
        assert_eq!(r.events(), [State(Music, Playing)]);
        r.fake.lock().unwrap().position = None;
        r.msg(Music, e500());
        assert_eq!(r.timers(), [(2000, Timer::Retry(Music))]);
        r.fire(Timer::Retry(Music));
        r.msg(Music, e500());
        assert_eq!(r.timers(), [(4000, Timer::Retry(Music))]);
        r.fire(Timer::Retry(Music));
        r.calls();
        r.state_changed(Music, GstState::Paused);
        assert!(r.calls().is_empty());
        r.msg(Music, e500());
        assert!(r.timers().is_empty());
        assert_eq!(
            r.events(),
            [
                State(Music, Loading),
                State(Music, Failed),
                State(Music, Idle),
                Done { id, ok: false }
            ]
        );
    }

    #[test]
    fn retries_count_again_after_a_minute_of_playback() {
        let r = Rig::new();
        let e = || Msg::Error(err(None, Some((7, 9))));
        r.h.play(Music, urls(&["https://example.com/a.mp3"]));
        r.pump();
        for delay in [1000, 2000] {
            r.msg(Music, e());
            assert_eq!(r.timers(), [(delay, Timer::Retry(Music))]);
            r.fire(Timer::Retry(Music));
        }
        r.now(60_000);
        r.msg(Music, e());
        assert_eq!(r.timers(), [(1000, Timer::Retry(Music))]);
    }

    #[test]
    fn retry_wait_keeps_the_pipeline_down_and_stop_cancels_it() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["http://192.168.1.50/a.mp3"]));
        r.pump();
        r.msg(
            Music,
            Msg::Error(err(Some("Service Unavailable (503), URL: x"), Some((7, 5)))),
        );
        r.events();
        r.calls();
        r.h.pause(Music);
        r.pump();
        assert!(r.calls().is_empty());
        assert_eq!(r.events(), [State(Music, Paused)]);
        r.h.stop(Music);
        r.pump();
        assert!(r.timers().is_empty());
        assert_eq!(r.events(), [Done { id, ok: false }, State(Music, Idle)]);
    }

    #[test]
    fn http_status_and_local_file_failures_are_final() {
        let mut r = Rig::new();
        let id = r.h.play(Music, urls(&["http://192.168.1.50/missing.flac"]));
        r.pump();
        r.msg(
            Music,
            Msg::Error(err(
                Some("Not Found (404), URL: http://192.168.1.50/missing.flac"),
                Some((7, 5)),
            )),
        );
        assert!(r.timers().is_empty());
        assert_eq!(
            r.events(),
            [
                State(Music, Loading),
                State(Music, Failed),
                State(Music, Idle),
                Done { id, ok: false }
            ]
        );
        let id = r.h.play(Music, urls(&["/data/a.mp3"]));
        r.pump();
        r.msg(Music, Msg::Error(err(None, Some((7, 5)))));
        assert!(r.timers().is_empty());
        assert_eq!(r.events().last(), Some(&Done { id, ok: false }));
    }

    #[test]
    fn failed_start_moves_on() {
        let mut r = Rig::new();
        r.fake.lock().unwrap().fail_next_start = true;
        let id = r.h.play(Music, urls(&["/a.mp3", "/b.mp3"]));
        r.pump();
        assert_eq!(
            r.calls(),
            [
                "ch0 Null",
                "ch0 uri file:///a.mp3",
                "ch0 Playing",
                "ch0 Null",
                "ch0 uri file:///b.mp3",
                "ch0 Playing"
            ]
        );
        r.msg(Music, Msg::Eos);
        assert_eq!(
            r.events(),
            [
                State(Music, Loading),
                State(Music, Failed),
                State(Music, Idle),
                Done { id, ok: false }
            ]
        );
    }

    #[test]
    fn clock_lost_restarts_the_pipeline_clock() {
        let mut r = Rig::new();
        r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.state_changed(Music, GstState::Playing);
        r.events();
        r.calls();
        r.msg(Music, Msg::ClockLost);
        assert_eq!(r.calls(), ["ch0 Paused", "ch0 Playing"]);
        assert!(r.events().is_empty());
        r.msg(Music, Msg::Warning("w".into()));
        r.msg(Music, Msg::Other);
        assert!(r.calls().is_empty());
        assert!(r.events().is_empty());
    }

    #[test]
    fn gain_ramps_while_playing_and_jumps_while_idle() {
        let r = Rig::new();
        r.h.set_channel_gain(Music, 0.2);
        r.pump();
        assert_eq!(r.calls(), ["ch0 volume 0.20000000298023224"]);
        assert!(r.timers().is_empty());
        r.h.set_channel_gain(Music, 1.0);
        r.pump();
        r.calls();
        r.h.play(Music, urls(&["/a.mp3"]));
        r.pump();
        r.calls();
        r.h.set_channel_gain(Music, 0.08);
        r.h.set_channel_gain(Music, 0.08);
        r.pump();
        assert_eq!(r.timers(), [(20, Timer::Ramp(Music))]);
        let mut ticks = 0;
        while r.fire(Timer::Ramp(Music)) {
            ticks += 1;
        }
        let vols: Vec<f64> = r
            .calls()
            .iter()
            .map(|c| c.strip_prefix("ch0 volume ").unwrap().parse().unwrap())
            .collect();
        assert_eq!(vols.len(), ticks + 1);
        assert!((vols[0] - 0.95).abs() < 1e-12);
        assert!(vols.windows(2).all(|w| w[1] < w[0]));
        assert_eq!(*vols.last().unwrap(), f64::from(0.08f32));
        assert!(r.timers().is_empty());
    }

    #[test]
    fn speech_gain_reaches_only_its_own_announce_item() {
        let r = Rig::new();
        r.h.play_speech(urls(&["/answer.wav"]));
        r.pump();
        let gain = r.fake.lock().unwrap().speech_gain.clone().unwrap();
        let current = || f32::from_bits(gain.load(Ordering::Relaxed));
        assert!((current() - 1.0).abs() < f32::EPSILON);
        r.h.set_speech_gain_db(6);
        assert!((current() - 1.995_262).abs() < 0.000_01);
        r.h.set_speech_gain_db(-6);
        assert!((current() - 0.501_187).abs() < 0.000_01);
        r.h.play(Announce, urls(&["/wake.wav"]));
        r.pump();
        assert!(r.fake.lock().unwrap().speech_gain.is_none());
    }

    #[test]
    fn idle_announce_yields_to_a_pending_announce_and_stops_only_itself() {
        let mut r = Rig::new();
        let answer = r.h.play(Announce, urls(&["/answer.wav"]));
        assert_eq!(r.h.play_idle_announce("/thinking.wav".into()), None);
        r.pump();
        r.calls();
        r.events();
        r.h.stop_announce(PlayId(answer.0 + 100));
        r.pump();
        assert!(r.calls().is_empty());
        assert!(r.events().is_empty());
        r.h.stop(Announce);
        r.pump();
        r.calls();
        r.events();
        let cue = r.h.play_idle_announce("/thinking.wav".into()).unwrap();
        r.h.stop_announce(cue);
        r.pump();
        assert!(r.calls().is_empty());
        assert_eq!(r.events(), [Done { id: cue, ok: false }]);
        let cue = r.h.play_idle_announce("/thinking.wav".into()).unwrap();
        r.pump();
        assert!(r.calls().iter().any(|c| c.contains("thinking.wav")));
        r.events();
        let next = r.h.play(Announce, urls(&["/answer.wav"]));
        assert_eq!(r.events(), [Done { id: cue, ok: false }]);
        r.pump();
        r.calls();
        r.events();
        r.h.stop_announce(cue);
        r.pump();
        assert!(r.calls().is_empty());
        assert!(r.events().is_empty());
        assert_ne!(next, cue);
    }
}
