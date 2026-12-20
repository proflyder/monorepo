use std::collections::VecDeque;
use std::io::Read as _;
use std::os::fd::{AsRawFd as _, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pulsar_alsa::Format;
use pulsar_model::Playback;
use tracing::{debug, error, info, warn};

use crate::device::{AlsaDevice, PcmDevice, PcmInfo, PcmRequest, Recovery, recover};

pub const CAPS: &str = "audio/x-raw,format=S16LE,layout=interleaved,rate=48000,channels=2";
const RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const FRAME_BYTES: usize = 4;

const fn ms_bytes(ms: u32) -> usize {
    RATE as usize * FRAME_BYTES * ms as usize / 1000
}

#[derive(Clone, Copy, Debug)]
pub struct OutputTuning {
    pub prime_ms: u32,
    pub low_periods: usize,
    pub queue_ms: u32,
    pub pad_ms: u32,
    pub drain_slack_ms: u64,
    pub slice_ms: u64,
}

impl OutputTuning {
    pub const ANNOUNCE: Self = Self {
        prime_ms: 200,
        low_periods: 2,
        queue_ms: 1000,
        pad_ms: 100,
        drain_slack_ms: 500,
        slice_ms: 10,
    };
}

impl Default for OutputTuning {
    fn default() -> Self {
        Self::ANNOUNCE
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutEvent {
    Started(u64),
    PlayedOut(u64),
    Failed(u64),
}

#[derive(Default)]
struct FeedState {
    speech_gain: Option<Arc<AtomicU32>>,
    limiter: Limiter,
    data: VecDeque<u8>,
    eof: bool,
    cancelled: bool,
}

impl FeedState {
    fn pcm_gain(&self, channel_gain: f32) -> f32 {
        let speech = self
            .speech_gain
            .as_ref()
            .map_or(1.0, |g| f32::from_bits(g.load(Ordering::Relaxed)));
        channel_gain * speech
    }

    fn writable(&self, gain: f32) -> usize {
        let frames = self.data.len() / FRAME_BYTES;
        if gain <= 1.0 {
            return frames;
        }
        let remaining = LIMITER_BLOCK - self.limiter.offset;
        if !self.eof && frames < remaining + LIMITER_BLOCK {
            return 0;
        }
        frames.min(remaining)
    }
}

const LIMITER_BLOCK: usize = RATE as usize / 200;
const LIMITER_CEILING: f32 = 29204.0;
const LIMITER_RELEASE: f32 = 0.05;

#[derive(Default)]
struct Limiter {
    start: f32,
    end: f32,
    offset: usize,
    planned: bool,
}

impl Limiter {
    #[allow(clippy::cast_precision_loss, reason = "frame index within one block")]
    fn level(&self, frame: usize) -> f32 {
        self.start + (self.end - self.start) * (frame as f32 / LIMITER_BLOCK as f32)
    }

    fn plan(&mut self, data: &VecDeque<u8>, gain: f32) {
        if self.planned {
            return;
        }
        let mut bytes = data
            .iter()
            .copied()
            .take(data.len() / FRAME_BYTES * FRAME_BYTES);
        let mut peak_limit = || {
            let mut peak = 0;
            for _ in 0..LIMITER_BLOCK * CHANNELS as usize {
                let (Some(lo), Some(hi)) = (bytes.next(), bytes.next()) else {
                    break;
                };
                peak = peak.max(i16::from_le_bytes([lo, hi]).unsigned_abs());
            }
            gain.min(LIMITER_CEILING / f32::from(peak.max(1)))
        };
        let current = peak_limit();
        let next = peak_limit();
        self.start = if self.end == 0.0 {
            current
        } else {
            self.end.min(current)
        };
        self.end = (self.start + (gain - self.start) * LIMITER_RELEASE)
            .min(current)
            .min(next);
        self.planned = true;
    }

    const fn advance(&mut self, written: usize) {
        self.offset = (self.offset + written) % LIMITER_BLOCK;
        self.planned = self.offset != 0;
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "saturating to the i16 PCM scale"
)]
fn scale(sample: i16, gain: f32) -> i16 {
    (f32::from(sample) * gain) as i16
}

#[derive(Default)]
struct Feed {
    state: Mutex<FeedState>,
    space: Condvar,
}

impl Feed {
    fn lock(&self) -> MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cancel(&self) {
        let mut st = self.lock();
        st.cancelled = true;
        st.data.clear();
        drop(st);
        self.space.notify_all();
    }

    fn push(&self, chunk: &[u8], max: usize) {
        let mut st = self.lock();
        while st.data.len() >= max && !st.cancelled {
            st = self.space.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
        if !st.cancelled {
            st.data.extend(chunk);
        }
    }

    fn eof(&self) {
        self.lock().eof = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Priming,
    Playing,
    Draining,
}

struct Announce<D: PcmDevice> {
    device: D,
    tuning: OutputTuning,
    info: Option<PcmInfo>,
    cur: Option<(u64, Arc<Feed>)>,
    phase: Phase,
    started: bool,
    drain_deadline: Option<Instant>,
    pad_left: usize,
    scratch: Vec<u8>,
    silence: Vec<u8>,
    gain: Arc<AtomicU32>,
}

impl<D: PcmDevice> Announce<D> {
    pub fn new(device: D, tuning: OutputTuning, gain: Arc<AtomicU32>) -> Self {
        Self {
            device,
            tuning,
            info: None,
            cur: None,
            phase: Phase::Priming,
            started: false,
            drain_deadline: None,
            pad_left: 0,
            scratch: Vec::new(),
            silence: Vec::new(),
            gain,
        }
    }

    pub fn begin(&mut self, item: u64, feed: Arc<Feed>) {
        self.reset();
        self.cur = Some((item, feed));
    }

    pub fn reset(&mut self) {
        if let Some((_, feed)) = self.cur.take() {
            feed.cancel();
        }
        self.phase = Phase::Priming;
        self.started = false;
        self.drain_deadline = None;
        self.pad_left = 0;
        if self.device.is_open() {
            let opened = self.info.is_some();
            let _ = self.device.drop_frames();
            self.device.close();
            self.info = None;
            if opened {
                debug!("player: announce output closed");
            }
        }
    }

    fn finish(&mut self, ev: OutEvent, notify: &mut dyn FnMut(OutEvent)) {
        self.reset();
        notify(ev);
    }

    pub fn service(&mut self, notify: &mut dyn FnMut(OutEvent)) {
        let Some((item, feed)) = self.cur.as_ref().map(|(g, f)| (*g, Arc::clone(f))) else {
            return;
        };
        let mut st = feed.lock();
        if self.phase == Phase::Priming {
            let len = st.data.len();
            if len >= ms_bytes(self.tuning.prime_ms) || (st.eof && len >= FRAME_BYTES) {
                if self.info.is_none() {
                    drop(st);
                    if self.open().is_err() {
                        self.finish(OutEvent::Failed(item), notify);
                        return;
                    }
                    st = feed.lock();
                }
                self.phase = Phase::Playing;
                if !self.started {
                    self.started = true;
                    notify(OutEvent::Started(item));
                }
            } else if st.eof {
                drop(st);
                if self.info.is_some() {
                    self.start_drain();
                } else {
                    self.finish(OutEvent::PlayedOut(item), notify);
                }
                return;
            } else {
                drop(st);
                if self.keep_alive().is_err() {
                    self.finish(OutEvent::Failed(item), notify);
                }
                return;
            }
        }
        if self.phase == Phase::Playing {
            let Ok(wrote) = self.write(&mut st) else {
                drop(st);
                self.finish(OutEvent::Failed(item), notify);
                return;
            };
            let done = st.eof && st.data.len() < FRAME_BYTES;
            let empty =
                st.writable(st.pcm_gain(f32::from_bits(self.gain.load(Ordering::Relaxed)))) == 0;
            drop(st);
            if wrote {
                feed.space.notify_all();
            }
            if done {
                self.start_drain();
            } else if empty && self.fill().is_some_and(|f| f < self.low_frames()) {
                info!("player: announce output stalled, priming again");
                self.phase = Phase::Priming;
                if self.keep_alive().is_err() {
                    self.finish(OutEvent::Failed(item), notify);
                }
            }
            return;
        }
        drop(st);
        self.drain(item, notify);
    }

    fn low_frames(&self) -> usize {
        self.info.map_or(0, |i| {
            (self.tuning.low_periods * i.period_frames).min(i.buffer_frames / 2)
        })
    }

    fn fill(&mut self) -> Option<usize> {
        let info = self.info?;
        let avail = self.device.avail().ok()?;
        Some(info.buffer_frames.saturating_sub(avail))
    }

    fn keep_alive(&mut self) -> Result<(), ()> {
        let Some(info) = self.info else {
            return Ok(());
        };
        let avail = match self.device.avail() {
            Ok(n) => n,
            Err(e) => {
                let mut xruns = 0;
                return match recover(&mut self.device, e, &mut xruns) {
                    Recovery::Fatal(e) => {
                        error!(
                            "player: announce output error {}",
                            pulsar_alsa::strerror(e.code)
                        );
                        Err(())
                    }
                    _ => Ok(()),
                };
            }
        };
        let fill = info.buffer_frames.saturating_sub(avail);
        if fill >= self.low_frames() || avail < info.period_frames {
            return Ok(());
        }
        match self.device.write(&self.silence, info.period_frames) {
            Ok(_) => Ok(()),
            Err(e) => {
                let mut xruns = 0;
                match recover(&mut self.device, e, &mut xruns) {
                    Recovery::Fatal(e) => {
                        error!(
                            "player: announce output error {}",
                            pulsar_alsa::strerror(e.code)
                        );
                        Err(())
                    }
                    _ => Ok(()),
                }
            }
        }
    }

    fn write(&mut self, st: &mut FeedState) -> Result<bool, ()> {
        let mut wrote = false;
        loop {
            let gain = st.pcm_gain(f32::from_bits(self.gain.load(Ordering::Relaxed)));
            let frames = st.writable(gain);
            if frames == 0 {
                return Ok(wrote);
            }
            if self.info.is_none() {
                return Err(());
            }
            let avail = match self.device.avail() {
                Ok(n) => n,
                Err(e) => {
                    let mut xruns = 0;
                    if let Recovery::Fatal(e) = recover(&mut self.device, e, &mut xruns) {
                        error!(
                            "player: announce output error {}",
                            pulsar_alsa::strerror(e.code)
                        );
                        return Err(());
                    }
                    continue;
                }
            };
            if avail == 0 {
                return Ok(wrote);
            }
            let n = frames.min(avail);
            if gain > 1.0 {
                st.limiter.plan(&st.data, gain);
            }
            let (head, tail) = st.data.as_slices();
            let head_frames = head.len() / FRAME_BYTES;
            let res = if gain == 1.0 && head_frames > 0 {
                let n = n.min(head_frames);
                self.device.write(&head[..n * FRAME_BYTES], n)
            } else {
                self.scratch.clear();
                let mut bytes = head.iter().chain(tail).copied().take(n * FRAME_BYTES);
                for frame in 0..n {
                    let level = if gain > 1.0 {
                        st.limiter.level(st.limiter.offset + frame)
                    } else {
                        gain
                    };
                    for _ in 0..CHANNELS {
                        let (Some(lo), Some(hi)) = (bytes.next(), bytes.next()) else {
                            break;
                        };
                        let v = scale(i16::from_le_bytes([lo, hi]), level);
                        self.scratch.extend_from_slice(&v.to_le_bytes());
                    }
                }
                self.device.write(&self.scratch, n)
            };
            match res {
                Ok(0) => return Ok(wrote),
                Ok(w) => {
                    if gain > 1.0 {
                        st.limiter.advance(w);
                    } else {
                        st.limiter = Limiter::default();
                    }
                    st.data.drain(..w * FRAME_BYTES);
                    wrote = true;
                }
                Err(e) => {
                    let mut xruns = 0;
                    if let Recovery::Fatal(e) = recover(&mut self.device, e, &mut xruns) {
                        error!(
                            "player: announce output error {}",
                            pulsar_alsa::strerror(e.code)
                        );
                        return Err(());
                    }
                }
            }
        }
    }

    fn start_drain(&mut self) {
        let Some(info) = self.info else {
            return;
        };
        self.phase = Phase::Draining;
        let buffer = Duration::from_micros(info.buffer_frames as u64 * 1_000_000 / u64::from(RATE));
        self.drain_deadline =
            Some(Instant::now() + buffer + Duration::from_millis(self.tuning.drain_slack_ms));
        self.pad_left = RATE as usize * self.tuning.pad_ms as usize / 1000;
    }

    fn drain(&mut self, item: u64, notify: &mut dyn FnMut(OutEvent)) {
        let Some(info) = self.info else {
            self.finish(OutEvent::PlayedOut(item), notify);
            return;
        };
        while self.pad_left > 0 {
            let n = match self.device.avail() {
                Ok(a) => a.min(self.pad_left).min(info.period_frames),
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            match self.device.write(&self.silence[..n * FRAME_BYTES], n) {
                Ok(w) => self.pad_left -= w,
                Err(_) => break,
            }
        }
        let played = match self.device.delay() {
            Ok(d) => self.pad_left == 0 && d <= 0,
            Err(_) => true,
        };
        if played || self.drain_deadline.is_some_and(|t| Instant::now() >= t) {
            if !played {
                warn!("player: announce output play-out timed out");
            }
            self.finish(OutEvent::PlayedOut(item), notify);
        }
    }

    fn open(&mut self) -> Result<(), ()> {
        let req = PcmRequest {
            format: Format::S16Le,
            channels: CHANNELS,
            rate: RATE,
            rate_exact: true,
            period_frames: None,
            buffer_frames: None,
        };
        let info = self.device.open(&req).map_err(|e| {
            error!(
                "player: announce output '{}' {} failed: {e}",
                self.device.name(),
                e.step.as_str()
            );
        })?;
        self.info = Some(info);
        self.silence.resize(info.period_frames * FRAME_BYTES, 0);
        debug!(
            "player: announce output open (period {}, buffer {} frames)",
            info.period_frames, info.buffer_frames
        );
        Ok(())
    }
}

enum Cmd {
    Start(u64, Arc<Feed>),
    Flush,
    Quit,
}

struct Item {
    #[allow(dead_code, reason = "held for its drop only")]
    sink_end: UnixStream,
    feed: Arc<Feed>,
}

pub struct Output {
    cmds: Sender<Cmd>,
    gain: Arc<AtomicU32>,
    item: Option<Item>,
    thread: Option<JoinHandle<()>>,
    queue_bytes: usize,
}

impl Output {
    pub fn spawn(
        playback: &'static Playback,
        tuning: OutputTuning,
        notify: Box<dyn Fn(OutEvent) + Send>,
    ) -> Option<Self> {
        let (cmds, rx) = mpsc::channel();
        let gain = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let queue = ms_bytes(tuning.queue_ms);
        let writer = Writer {
            core: Announce::new(
                AlsaDevice::from_playback(playback),
                tuning,
                Arc::clone(&gain),
            ),
            notify,
            rx,
        };
        let thread = std::thread::Builder::new()
            .name("announce-out".into())
            .spawn(move || writer.run())
            .inspect_err(|e| error!("player: announce output thread: {e}"))
            .ok()?;
        Some(Self {
            cmds,
            gain,
            item: None,
            thread: Some(thread),
            queue_bytes: queue,
        })
    }

    pub fn begin(&mut self, item: u64, speech_gain: Option<Arc<AtomicU32>>) -> Option<RawFd> {
        self.flush();
        let (src, sink_end) = UnixStream::pair()
            .inspect_err(|e| error!("player: announce socketpair: {e}"))
            .ok()?;
        sink_end
            .set_nonblocking(true)
            .inspect_err(|e| error!("player: announce socket: {e}"))
            .ok()?;
        let feed = Arc::new(Feed {
            state: Mutex::new(FeedState {
                speech_gain,
                ..FeedState::default()
            }),
            space: Condvar::new(),
        });
        let reader_feed = Arc::clone(&feed);
        let queue = self.queue_bytes;
        std::thread::Builder::new()
            .name("announce-rd".into())
            .spawn(move || read_feed(src, &reader_feed, queue))
            .inspect_err(|e| error!("player: announce reader thread: {e}"))
            .ok()?;
        let _ = self.cmds.send(Cmd::Start(item, Arc::clone(&feed)));
        let fd = sink_end.as_raw_fd();
        self.item = Some(Item { sink_end, feed });
        Some(fd)
    }

    pub fn end(&mut self) {
        self.item = None;
    }

    pub fn set_gain(&self, gain: f64) {
        #[allow(clippy::cast_possible_truncation, reason = "a gain 0..1")]
        self.gain.store((gain as f32).to_bits(), Ordering::Relaxed);
    }

    pub fn flush(&mut self) {
        if let Some(item) = self.item.take() {
            item.feed.cancel();
        }
        let _ = self.cmds.send(Cmd::Flush);
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.flush();
        let _ = self.cmds.send(Cmd::Quit);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            error!("player: announce output thread panicked");
        }
    }
}

struct Writer {
    core: Announce<AlsaDevice>,
    notify: Box<dyn Fn(OutEvent) + Send>,
    rx: Receiver<Cmd>,
}

impl Writer {
    fn run(mut self) {
        loop {
            let slice = Duration::from_millis(self.core.tuning.slice_ms);
            let cmd = if self.core.cur.is_some() {
                match self.rx.recv_timeout(slice) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match self.rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => break,
                }
            };
            if let Some(mut c) = cmd {
                loop {
                    match c {
                        Cmd::Start(item, feed) => self.core.begin(item, feed),
                        Cmd::Flush => self.core.reset(),
                        Cmd::Quit => {
                            self.core.reset();
                            return;
                        }
                    }
                    match self.rx.try_recv() {
                        Ok(next) => c = next,
                        Err(_) => break,
                    }
                }
            }
            let notify = &mut self.notify;
            self.core.service(&mut |ev| notify(ev));
        }
        self.core.reset();
    }
}

fn read_feed(mut src: UnixStream, feed: &Feed, max: usize) {
    let mut chunk = [0u8; 4096];
    loop {
        let n = match src.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                warn!("player: announce read: {e}");
                break;
            }
        };
        feed.push(&chunk[..n], max);
    }
    feed.eof();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeDevice;

    struct Rig {
        feed: Arc<Feed>,
        core: Announce<FakeDevice>,
        events: Vec<OutEvent>,
    }

    impl Rig {
        fn new(tuning: OutputTuning) -> Self {
            let dev = FakeDevice::new(4800, 1200);
            Self {
                feed: Arc::new(Feed::default()),
                core: Announce::new(dev, tuning, Arc::new(AtomicU32::new(1.0f32.to_bits()))),
                events: Vec::new(),
            }
        }

        fn push(&self, frames: usize) {
            let bytes: Vec<u8> = std::iter::repeat_n(0x11u8, frames * FRAME_BYTES).collect();
            self.feed.push(&bytes, usize::MAX);
        }

        fn service(&mut self) {
            let ev = &mut self.events;
            self.core.service(&mut |e| ev.push(e));
        }

        fn tuning() -> OutputTuning {
            OutputTuning {
                prime_ms: 200,
                low_periods: 2,
                queue_ms: 1000,
                pad_ms: 100,
                drain_slack_ms: 0,
                slice_ms: 10,
            }
        }
    }

    #[test]
    fn primes_before_writing_and_reports_started() {
        let mut r = Rig::new(Rig::tuning());
        r.core.begin(7, Arc::clone(&r.feed));
        r.push(480);
        r.service();
        assert!(r.events.is_empty());
        assert!(r.core.info.is_none());
        r.push(9600);
        r.service();
        assert_eq!(r.events, [OutEvent::Started(7)]);
        assert!(r.core.info.is_some());
        assert!(r.core.device.written_frames > 0);
    }

    #[test]
    fn end_of_item_pads_then_plays_out() {
        let mut r = Rig::new(Rig::tuning());
        r.core.begin(1, Arc::clone(&r.feed));
        r.push(9600);
        r.service();
        r.events.clear();
        r.feed.eof();
        r.service();
        for _ in 0..60 {
            r.service();
            if !r.events.is_empty() {
                break;
            }
        }
        assert!(r.events.is_empty(), "played out before the device drained");
        for _ in 0..10 {
            r.core.device.play(usize::MAX);
            r.service();
            if !r.events.is_empty() {
                break;
            }
        }
        assert_eq!(r.events, [OutEvent::PlayedOut(1)]);
    }

    #[test]
    fn stall_keeps_the_device_fed_with_silence() {
        let mut r = Rig::new(Rig::tuning());
        r.core.begin(1, Arc::clone(&r.feed));
        r.push(9600);
        r.service();
        r.core.device.play(usize::MAX);
        r.service();
        r.core.device.play(usize::MAX);
        let before = r.core.device.written_frames;
        r.service();
        assert!(r.core.device.written_frames > before);
        assert_eq!(r.core.phase, Phase::Priming);
    }

    #[test]
    fn underrun_is_recovered_and_the_item_continues() {
        let mut r = Rig::new(Rig::tuning());
        r.core.begin(1, Arc::clone(&r.feed));
        r.push(9600);
        r.core.device.fail_write = Some(-libc::EPIPE);
        r.service();
        assert!(r.core.device.prepared > 0);
        assert_eq!(r.events, [OutEvent::Started(1)]);
    }

    #[test]
    fn a_failed_open_fails_the_item() {
        let mut r = Rig::new(Rig::tuning());
        r.core.device.fail_open = Some(crate::device::Step::Open);
        r.core.begin(3, Arc::clone(&r.feed));
        r.push(9600);
        r.service();
        assert_eq!(r.events, [OutEvent::Failed(3)]);
    }

    #[test]
    fn speech_gain_multiplies_the_channel_gain_live() {
        let gain = Arc::new(AtomicU32::new(10.0_f32.powf(0.3).to_bits()));
        let st = FeedState {
            speech_gain: Some(Arc::clone(&gain)),
            ..FeedState::default()
        };
        assert!(
            (f32::from(scale(10000, st.pcm_gain(0.5))) - 10000.0 * 0.5 * 1.995_262).abs() <= 1.0
        );
        gain.store(10.0_f32.powf(-0.3).to_bits(), Ordering::Relaxed);
        assert_eq!(scale(10000, st.pcm_gain(1.0)), 5011);
        assert_eq!(scale(i16::MIN, st.pcm_gain(0.0)), 0);
        assert_eq!(scale(30000, FeedState::default().pcm_gain(0.5)), 15000);
    }

    #[test]
    #[allow(clippy::cast_possible_truncation)]
    fn neutral_speech_gain_preserves_every_sample() {
        let st = FeedState {
            speech_gain: Some(Arc::new(AtomicU32::new(1.0_f32.to_bits()))),
            ..FeedState::default()
        };
        for master in [1.0, 0.5] {
            let gain = st.pcm_gain(master);
            for s in i16::MIN..=i16::MAX {
                assert_eq!(scale(s, gain), (f32::from(s) * master) as i16);
            }
        }
    }

    #[test]
    fn limiter_anticipates_stereo_peak_and_recovers_slowly() {
        let mut st = FeedState::default();
        let gain = 10.0_f32.powf(0.6);
        for right in [1000_i16, i16::MIN, 1000, 1000] {
            for _ in 0..LIMITER_BLOCK {
                st.data.extend(1000_i16.to_le_bytes());
                st.data.extend(right.to_le_bytes());
            }
        }
        st.limiter.plan(&st.data, gain);
        assert_eq!(scale(1000, st.limiter.level(0)), 3981);
        let middle = st.limiter.level(LIMITER_BLOCK / 2);
        st.limiter.plan(&st.data, gain);
        assert!((st.limiter.level(LIMITER_BLOCK / 2) - middle).abs() < f32::EPSILON);
        assert!(middle < gain && middle > 1.0);
        let boundary = st.limiter.level(LIMITER_BLOCK);
        assert_eq!(scale(i16::MIN, boundary), -29204);
        for n in [37, LIMITER_BLOCK - 37, LIMITER_BLOCK] {
            st.data.drain(..n * FRAME_BYTES);
            st.limiter.advance(n);
            st.limiter.plan(&st.data, gain);
            if n == 37 {
                assert!((st.limiter.level(LIMITER_BLOCK / 2) - middle).abs() < f32::EPSILON);
                assert_eq!(st.writable(gain), LIMITER_BLOCK - 37);
            } else {
                assert!((st.limiter.level(0) - boundary).abs() < f32::EPSILON);
            }
        }
        assert!(st.limiter.end > boundary && st.limiter.end < 1.1);
    }

    #[test]
    fn lowering_gain_after_peak_preserves_release_even_mid_block() {
        let mut limiter = Limiter::default();
        let mut data = VecDeque::new();
        data.extend(i16::MIN.to_le_bytes());
        data.extend(0_i16.to_le_bytes());
        for _ in 1..3 * LIMITER_BLOCK {
            data.extend(7000_i16.to_le_bytes());
            data.extend(7000_i16.to_le_bytes());
        }
        limiter.plan(&data, 10.0_f32.powf(0.6));
        limiter.advance(LIMITER_BLOCK);
        data.drain(..LIMITER_BLOCK * FRAME_BYTES);
        limiter.plan(&data, 10.0_f32.powf(0.55));
        assert_eq!(scale(7000, limiter.level(0)), 6238);
        let halfway = limiter.level(LIMITER_BLOCK / 2);
        assert!(halfway > limiter.start && halfway < limiter.end);
        limiter.advance(LIMITER_BLOCK / 2);
        data.drain(..LIMITER_BLOCK / 2 * FRAME_BYTES);
        limiter.plan(&data, 10.0_f32.powf(0.5));
        assert!((limiter.level(limiter.offset) - halfway).abs() < f32::EPSILON);
    }

    #[test]
    fn changing_gain_before_peak_keeps_the_attack_boundary() {
        let mut st = FeedState::default();
        for right in [1000_i16, i16::MIN, 1000] {
            for _ in 0..LIMITER_BLOCK {
                st.data.extend(1000_i16.to_le_bytes());
                st.data.extend(right.to_le_bytes());
            }
        }
        st.limiter.plan(&st.data, 10.0_f32.powf(0.55));
        let level = st.limiter.level(64);
        st.data.drain(..64 * FRAME_BYTES);
        st.limiter.advance(64);
        let gain = 10.0_f32.powf(0.6);
        st.limiter.plan(&st.data, gain);
        assert_eq!(st.writable(gain), LIMITER_BLOCK - 64);
        assert!((st.limiter.level(st.limiter.offset) - level).abs() < f32::EPSILON);
        assert!(level > 2.8);
        st.data.drain(..(LIMITER_BLOCK - 64) * FRAME_BYTES);
        st.limiter.advance(LIMITER_BLOCK - 64);
        st.limiter.plan(&st.data, gain);
        assert_eq!(scale(i16::MIN, st.limiter.level(0)), -29204);
    }

    #[test]
    fn short_stream_waits_for_lookahead_but_drains_final_peak() {
        let mut st = FeedState::default();
        st.data.extend(i16::MAX.to_le_bytes());
        st.data.extend(0_i16.to_le_bytes());
        st.data.push_back(1);
        assert_eq!(st.writable(4.0), 0);
        assert_eq!(st.writable(1.0), 1);
        st.eof = true;
        assert_eq!(st.writable(4.0), 1);
        st.limiter.plan(&st.data, 4.0);
        assert!(scale(i16::MAX, st.limiter.level(0)).abs_diff(29204) <= 1);
    }

    #[test]
    fn boosted_speech_is_written_through_the_limiter() {
        let mut r = Rig::new(Rig::tuning());
        let gain = Arc::new(AtomicU32::new(2.0_f32.to_bits()));
        r.feed.lock().speech_gain = Some(gain);
        r.core.begin(1, Arc::clone(&r.feed));
        {
            let mut st = r.feed.lock();
            for _ in 0..4 * LIMITER_BLOCK {
                st.data.extend(20000_i16.to_le_bytes());
                st.data.extend(20000_i16.to_le_bytes());
            }
            st.eof = true;
        }
        for _ in 0..20 {
            r.core.service(&mut |_| {});
        }
        assert!(r.feed.lock().data.is_empty());
        assert!(r.core.device.written_frames >= 4 * LIMITER_BLOCK);
    }
}
