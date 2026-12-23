use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use home_actor::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::{debug, info, warn};

use crate::codec::{Codec, OpusCodec, Upsampler};
use crate::jitter::{JitterBuffer, Playout};
use crate::machine::{Action, CallPhase, Machine, SignalEvent};
use crate::rtc::{Peer, PeerOutput};
use crate::signaling::{SignalError, Signaling, WatchMessage};
use crate::{CallConfig, CallEvent, FRAME_MS, RING_MS};

#[derive(Clone, Copy, Debug, Default)]
pub struct SinkStats {
    pub queued_ms: u32,
    pub written_ms: u64,
    pub partial: u64,
    pub overflow: u64,
    pub xrun: u64,
}

pub trait Downlink: Send + Sync {
    fn write(&self, pcm: &[i16]);
    fn flush(&self);
    fn stats(&self) -> SinkStats {
        SinkStats::default()
    }
    fn queued_ms(&self) -> u32 {
        self.stats().queued_ms
    }
}

enum Cmd {
    Mute(bool),
    Hangup,
    Uplink(Vec<i16>),
}

#[derive(Clone)]
pub struct CallHandle {
    cmds: Handle<Cmd>,
    phase: Rc<Cell<CallPhase>>,
    muted: Rc<Cell<bool>>,
    enabled: bool,
}

impl CallHandle {
    #[must_use]
    pub fn available(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub fn phase(&self) -> CallPhase {
        self.phase.get()
    }

    #[must_use]
    pub fn muted(&self) -> bool {
        self.muted.get()
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        let _ = self.cmds.send(Cmd::Mute(muted));
    }

    pub fn hangup(&self) {
        let _ = self.cmds.send(Cmd::Hangup);
    }

    pub fn push_uplink(&self, pcm: &[i16]) {
        if !self.muted.get() {
            let _ = self.cmds.send(Cmd::Uplink(pcm.to_vec()));
        }
    }
}

pub fn spawn(
    config: Option<CallConfig>,
    downlink: Option<Arc<dyn Downlink>>,
) -> (CallHandle, UnboundedReceiver<CallEvent>) {
    let (commands, commands_rx) = home_actor::channel();
    let (events, events_rx) = unbounded_channel();
    let phase = Rc::new(Cell::new(CallPhase::Idle));
    let muted = Rc::new(Cell::new(false));
    let (Some(config), Some(downlink)) = (config, downlink) else {
        return (
            CallHandle {
                cmds: commands,
                phase,
                muted,
                enabled: false,
            },
            events_rx,
        );
    };
    let handle = CallHandle {
        cmds: commands,
        phase: Rc::clone(&phase),
        muted: Rc::clone(&muted),
        enabled: true,
    };
    pulsar_core::supervisor().spawn_local(
        "call",
        run(config, downlink, commands_rx, events, Rc::clone(&phase)),
    );
    (handle, events_rx)
}

const UNARY_TIMEOUT: Duration = Duration::from_secs(5);
const RECONNECT_MIN: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(30);

async fn run(
    config: CallConfig,
    downlink: Arc<dyn Downlink>,
    mut commands: UnboundedReceiver<Cmd>,
    events: UnboundedSender<CallEvent>,
    phase: Rc<Cell<CallPhase>>,
) {
    let signaling = match Signaling::new(&config, UNARY_TIMEOUT) {
        Ok(signaling) => signaling,
        Err(error) => {
            warn!("call: disabled: {error}");
            while let Some(command) = commands.recv().await {
                if matches!(command, Cmd::Hangup) {
                    break;
                }
            }
            return;
        }
    };
    let ctx = Ctx {
        signaling: &signaling,
        events: &events,
        phase: &phase,
        downlink: &downlink,
    };
    let mut backoff = RECONNECT_MIN;
    loop {
        match session(&ctx, &mut commands, &mut backoff).await {
            Ok(()) => {}
            Err(error) => warn!("call: signaling: {error}"),
        }
        phase.set(CallPhase::Idle);
        downlink.flush();
        let _ = events.send(CallEvent::Ended);
        tokio::select! {
            () = tokio::time::sleep(backoff) => {}
            command = commands.recv() => {
                if command.is_none() {
                    return;
                }
            }
        }
        backoff = (backoff * 2).min(RECONNECT_MAX);
    }
}

struct Ctx<'a> {
    signaling: &'a Signaling,
    events: &'a UnboundedSender<CallEvent>,
    phase: &'a Rc<Cell<CallPhase>>,
    downlink: &'a Arc<dyn Downlink>,
}

impl Ctx<'_> {
    async fn apply(&self, actions: Vec<Action>, machine: &mut Machine, media: &mut Option<Media>) {
        let mut actions = VecDeque::from(actions);
        while let Some(action) = actions.pop_front() {
            match action {
                Action::Answer { call_id } => {
                    if let Err(error) = self.signaling.answer(&call_id).await {
                        warn!("call: answer failed: {error}");
                        actions.extend(machine.media_failed());
                    }
                }
                Action::Hangup { call_id, reason } => {
                    if let Err(error) = self.signaling.hangup(&call_id, reason).await {
                        debug!("call: hangup failed: {error}");
                    }
                }
                Action::Emit(event) => {
                    self.phase.set(machine.phase());
                    if event == CallEvent::Ended {
                        self.teardown(media);
                    }
                    if event == CallEvent::Active {
                        info!("call: active");
                    }
                    let _ = self.events.send(event);
                }
            }
        }
    }

    async fn fail_media(&self, machine: &mut Machine, media: &mut Option<Media>) {
        self.apply(machine.media_failed(), machine, media).await;
    }

    fn teardown(&self, media: &mut Option<Media>) {
        if let Some(mut m) = media.take() {
            m.peer.close();
        }
        self.downlink.flush();
    }
}

type OpusPacket = Vec<u8>;

struct Timeline {
    anchor: Option<Anchor>,
}

#[derive(Clone, Copy)]
struct Anchor {
    time: u64,
    seq: u64,
    samples: u64,
}

impl Timeline {
    fn new() -> Self {
        Self { anchor: None }
    }

    fn seq(&mut self, time: u64, samples: usize) -> u64 {
        let samples = samples.max(1) as u64;
        let Some(anchor) = self.anchor else {
            self.anchor = Some(Anchor {
                time,
                seq: 0,
                samples,
            });
            return 0;
        };
        let step = anchor.samples.max(1);
        let (frames, forward) = if time >= anchor.time {
            ((time - anchor.time + step / 2) / step, true)
        } else {
            ((anchor.time - time + step / 2) / step, false)
        };
        if frames == 0 {
            return anchor.seq;
        }
        if forward {
            let seq = anchor.seq + frames;
            self.anchor = Some(Anchor { time, seq, samples });
            seq
        } else {
            anchor.seq.saturating_sub(frames)
        }
    }
}

const DOWNLINK_TARGET_MS: u32 = 60;
const MAX_FRAMES_PER_PUMP: usize = 5;
const REPORT_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default)]
struct PlayoutCounters {
    decode_errors: u64,
    plc: u64,
    fec: u64,
}

struct DownlinkPlayback<'a, C: Codec> {
    codec: &'a mut C,
    counters: &'a mut PlayoutCounters,
}

impl<C: Codec> Playout<OpusPacket> for DownlinkPlayback<'_, C> {
    type Output = Vec<i16>;

    fn frame(&mut self, packet: &OpusPacket) -> Vec<i16> {
        if let Some(pcm) = self.codec.decode(packet) {
            pcm
        } else {
            self.counters.decode_errors += 1;
            pulsar_metrics::call_decode_error();
            self.codec.conceal()
        }
    }

    fn lost(&mut self, next: Option<&OpusPacket>) -> Vec<i16> {
        if let Some(next) = next
            && let Some(pcm) = self.codec.decode_fec(next)
        {
            self.counters.fec += 1;
            pulsar_metrics::call_fec();
            return pcm;
        }
        self.counters.plc += 1;
        pulsar_metrics::call_plc();
        self.codec.conceal()
    }
}

fn playout<C: Codec>(
    jitter: &mut JitterBuffer<OpusPacket>,
    codec: &mut C,
    downlink: &dyn Downlink,
    counters: &mut PlayoutCounters,
) {
    let mut playback = DownlinkPlayback { codec, counters };
    for _ in 0..MAX_FRAMES_PER_PUMP {
        if downlink.queued_ms() >= DOWNLINK_TARGET_MS {
            break;
        }
        let now = pulsar_core::now_ms();
        let Some(pcm) = jitter.pop(now, &mut playback) else {
            break;
        };
        downlink.write(&pcm);
    }
}

struct Media {
    peer: Peer,
    codec: OpusCodec,
    jitter: JitterBuffer<OpusPacket>,
    upsampler: Upsampler,
    timeline: Timeline,
    rx_rtp: u64,
    seq_gap: u64,
    counters: PlayoutCounters,
    pushed: u64,
    late: u64,
    dup: u64,
    max_seq: Option<u64>,
    last_report: Instant,
}

impl Media {
    fn drive(&mut self, now: Instant) -> bool {
        self.peer.handle_timeout(now);
        let Ok((outputs, _deadline)) = self.peer.drain() else {
            return false;
        };
        for output in outputs {
            match output {
                PeerOutput::Connected => debug!("call: media connected"),
                PeerOutput::Disconnected => {
                    debug!("call: media disconnected");
                    return false;
                }
                PeerOutput::Audio { data, time } => {
                    self.rx_rtp += 1;
                    pulsar_metrics::call_rx_packet();
                    let Some(samples) = self.codec.packet_samples(&data) else {
                        self.counters.decode_errors += 1;
                        pulsar_metrics::call_decode_error();
                        continue;
                    };
                    let seq = self.timeline.seq(time, samples);
                    if let Some(max) = self.max_seq
                        && seq > max
                    {
                        self.seq_gap += seq - max - 1;
                        pulsar_metrics::call_packet_lost(seq - max - 1);
                    }
                    self.max_seq = Some(self.max_seq.map_or(seq, |max| max.max(seq)));
                    let now = pulsar_core::now_ms();
                    match self.jitter.push(seq, data, now) {
                        crate::jitter::Push::Queued => self.pushed += 1,
                        crate::jitter::Push::Late => self.late += 1,
                        crate::jitter::Push::Duplicate => self.dup += 1,
                    }
                }
            }
        }
        true
    }

    fn pump(&mut self, downlink: &Arc<dyn Downlink>, active: bool) {
        if active {
            playout(
                &mut self.jitter,
                &mut self.codec,
                downlink.as_ref(),
                &mut self.counters,
            );
        }
        self.report(downlink);
    }

    fn report(&mut self, downlink: &Arc<dyn Downlink>) {
        if self.last_report.elapsed() < REPORT_EVERY {
            return;
        }
        self.last_report = Instant::now();
        let sink = downlink.stats();
        info!(
            "call: rx_rtp={} seq_gap={} jitter_ms={} pushed={} late={} dup={} plc={} fec={} \
             decode_errors={} depth={} target={} queue_ms={} written_ms={} partial={} overflow={} \
             xrun={}",
            self.rx_rtp,
            self.seq_gap,
            self.jitter.depth_ms(),
            self.pushed,
            self.late,
            self.dup,
            self.counters.plc,
            self.counters.fec,
            self.counters.decode_errors,
            self.jitter.depth(),
            self.jitter.target_ms(),
            sink.queued_ms,
            sink.written_ms,
            sink.partial,
            sink.overflow,
            sink.xrun,
        );
    }

    fn uplink(&mut self, pcm: &[i16], now: Instant) -> bool {
        if !self.peer.is_connected() {
            return true;
        }
        self.upsampler.push(pcm);
        while let Some(frame) = self.upsampler.take_frame() {
            if let Some(packet) = self.codec.encode(&frame) {
                let _ = self.peer.write_audio(&packet, now);
            }
        }
        self.drive(now)
    }
}

async fn session(
    ctx: &Ctx<'_>,
    commands: &mut UnboundedReceiver<Cmd>,
    backoff: &mut Duration,
) -> Result<(), SignalError> {
    let _ = ctx.signaling.register("Колонка").await;
    let mut watch = ctx.signaling.watch().await?;
    *backoff = RECONNECT_MIN;
    debug!("call: signaling stream open");
    if let Ok(ice) = ctx.signaling.ice_config().await {
        debug!("call: {} ICE servers configured", ice.ice_servers.len());
    }
    let mut machine = Machine::new();
    let mut media: Option<Media> = None;
    let mut ring_deadline: Option<Instant> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(u64::from(FRAME_MS)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let ring = async {
            match ring_deadline {
                Some(deadline) => {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                }
                None => std::future::pending().await,
            }
        };
        let receiver = media.as_ref().map(|m| m.peer.receiver());
        let incoming = async {
            match &receiver {
                Some(receiver) => receiver.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            event = watch.next() => {
                let Some(message) = event? else {
                    return Err(SignalError::Closed);
                };
                match message {
                    WatchMessage::Call(signal) => {
                        if let SignalEvent::Ringing { .. } = &signal {
                            ring_deadline = Some(Instant::now() + Duration::from_millis(RING_MS));
                        }
                        let actions = machine.on_signal(signal);
                        ctx.apply(actions, &mut machine, &mut media).await;
                        if machine.phase() == CallPhase::Idle {
                            ring_deadline = None;
                        }
                    }
                    WatchMessage::Offer { call_id, sdp } => {
                        match open_media(&sdp).await {
                            Ok((peer, answer)) => {
                                if let Err(error) = ctx.signaling.send_sdp(&call_id, answer).await {
                                    warn!("call: sending the media answer failed: {error}");
                                    ctx.fail_media(&mut machine, &mut media).await;
                                    continue;
                                }
                                let _ = ctx.signaling.send_ice_end(&call_id).await;
                                media = new_media(peer);
                                if media.is_none() {
                                    warn!("call: opus codec unavailable");
                                    ctx.fail_media(&mut machine, &mut media).await;
                                }
                            }
                            Err(error) => {
                                debug!("call: media negotiation failed: {error}");
                                ctx.fail_media(&mut machine, &mut media).await;
                            }
                        }
                    }
                    WatchMessage::Ice { candidate, .. } => {
                        if let Some(m) = &mut media
                            && m.peer.add_remote_candidate(&candidate).is_err()
                        {
                            debug!("call: rejected remote ICE candidate");
                        }
                    }
                    WatchMessage::IceEnd { .. } | WatchMessage::Other => {}
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return Ok(()) };
                match command {
                    Cmd::Mute(m) => machine.set_muted(m),
                    Cmd::Uplink(pcm) => {
                        if machine.phase() == CallPhase::Active
                            && !machine.muted()
                            && let Some(m) = &mut media
                            && !m.uplink(&pcm, Instant::now())
                        {
                            ctx.fail_media(&mut machine, &mut media).await;
                        }
                    }
                    Cmd::Hangup => {
                        let actions = machine.local_hangup();
                        ctx.apply(actions, &mut machine, &mut media).await;
                        ring_deadline = None;
                    }
                }
            }
            () = ring, if ring_deadline.is_some() => {
                ring_deadline = None;
                let actions = machine.ring_elapsed();
                ctx.apply(actions, &mut machine, &mut media).await;
            }
            packet = incoming, if media.is_some() => {
                if let (Ok((packet, source, destination)), Some(m)) = (packet, media.as_mut()) {
                    m.peer.handle_input(&packet, source, destination);
                    if !m.drive(Instant::now()) {
                        ctx.fail_media(&mut machine, &mut media).await;
                    }
                }
            }
            _ = ticker.tick() => {
                let active = machine.phase() == CallPhase::Active;
                let lost = media.as_mut().is_some_and(|m| {
                    if !m.drive(Instant::now()) {
                        return true;
                    }
                    m.pump(ctx.downlink, active);
                    false
                });
                if lost {
                    ctx.fail_media(&mut machine, &mut media).await;
                }
            }
        }
    }
}

async fn open_media(sdp: &str) -> Result<(Peer, String), crate::rtc::PeerError> {
    let mut peer = Peer::bind().await?;
    let answer = peer.accept_offer(sdp)?;
    Ok((peer, answer))
}

fn new_media(peer: Peer) -> Option<Media> {
    debug!(
        "call: media opened (local port {}, jitter target {} ms)",
        peer.local_addr().port(),
        JitterBuffer::<OpusPacket>::new(FRAME_MS).target_ms()
    );
    Some(Media {
        peer,
        codec: OpusCodec::new()?,
        jitter: JitterBuffer::new(FRAME_MS),
        upsampler: Upsampler::new(),
        timeline: Timeline::new(),
        rx_rtp: 0,
        seq_gap: 0,
        counters: PlayoutCounters::default(),
        pushed: 0,
        late: 0,
        dup: 0,
        max_seq: None,
        last_report: Instant::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CALL_RATE, FRAME_SAMPLES};
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[derive(Default)]
    struct FakeDownlink {
        written: Mutex<Vec<i16>>,
        queued_ms: AtomicU32,
    }

    impl FakeDownlink {
        fn drain(&self, ms: u32) {
            if self.queued_ms.load(Ordering::Relaxed) > ms {
                self.queued_ms.fetch_sub(ms, Ordering::Relaxed);
            } else {
                self.queued_ms.store(0, Ordering::Relaxed);
            }
        }

        fn frames(&self) -> usize {
            self.written.lock().unwrap().len() / FRAME_SAMPLES
        }
    }

    impl Downlink for FakeDownlink {
        fn write(&self, pcm: &[i16]) {
            let ms = u32::try_from(pcm.len() * 1000 / CALL_RATE as usize).unwrap_or(u32::MAX);
            self.written.lock().unwrap().extend_from_slice(pcm);
            self.queued_ms.fetch_add(ms, Ordering::Relaxed);
        }

        fn flush(&self) {
            self.queued_ms.store(0, Ordering::Relaxed);
        }

        fn queued_ms(&self) -> u32 {
            self.queued_ms.load(Ordering::Relaxed)
        }
    }

    struct FakeCodec;

    impl Codec for FakeCodec {
        fn encode(&mut self, _pcm: &[i16]) -> Option<Vec<u8>> {
            None
        }

        fn decode(&mut self, packet: &[u8]) -> Option<Vec<i16>> {
            Some(vec![i16::from(*packet.first()?); FRAME_SAMPLES])
        }

        fn decode_fec(&mut self, _packet: &[u8]) -> Option<Vec<i16>> {
            None
        }

        fn conceal(&mut self) -> Vec<i16> {
            vec![-1; FRAME_SAMPLES]
        }

        fn packet_samples(&self, _packet: &[u8]) -> Option<usize> {
            Some(FRAME_SAMPLES)
        }
    }

    fn packet(seq: u8) -> OpusPacket {
        vec![seq]
    }

    #[test]
    fn a_late_tick_refills_the_output_queue_in_one_pass() {
        let sink = FakeDownlink::default();
        let mut codec = FakeCodec;
        let mut counters = PlayoutCounters::default();
        let mut jitter = JitterBuffer::new(FRAME_MS);
        for seq in 0..6u64 {
            jitter.push(seq, packet(seq as u8), 0);
        }
        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 3);
        assert_eq!(sink.queued_ms(), DOWNLINK_TARGET_MS);

        sink.drain(20);
        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 4);
        assert_eq!(sink.queued_ms(), DOWNLINK_TARGET_MS);

        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 4);

        let written = sink.written.lock().unwrap();
        for seq in 0..4 {
            assert_eq!(written[seq * FRAME_SAMPLES], seq as i16);
        }
    }

    #[test]
    fn steady_state_writes_frames_below_the_jitter_target() {
        let sink = FakeDownlink::default();
        let mut codec = FakeCodec;
        let mut counters = PlayoutCounters::default();
        let mut jitter = JitterBuffer::new(FRAME_MS);
        jitter.push(0, packet(0), 0);
        jitter.push(1, packet(1), 0);
        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 2, "both frames must play out");
        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 2);
        assert_eq!(counters.plc, 0);
    }

    #[test]
    fn a_gap_produces_one_concealed_frame() {
        let sink = FakeDownlink::default();
        let mut codec = FakeCodec;
        let mut counters = PlayoutCounters::default();
        let mut jitter = JitterBuffer::new(FRAME_MS);
        for seq in [0u64, 2, 3, 4] {
            jitter.push(seq, packet(seq as u8), 0);
        }
        playout(&mut jitter, &mut codec, &sink, &mut counters);
        assert_eq!(sink.frames(), 3);
        assert_eq!(counters.plc, 1);
        assert_eq!(counters.fec, 0);
    }

    #[test]
    fn the_timeline_uses_the_actual_frame_duration() {
        let mut timeline = Timeline::new();
        assert_eq!(timeline.seq(0, 960), 0);
        assert_eq!(timeline.seq(960, 960), 1);
        assert_eq!(timeline.seq(1920, 960), 2);
        assert_eq!(timeline.seq(2880, 2880), 3);
        assert_eq!(timeline.seq(5760, 2880), 4);
        assert_eq!(timeline.seq(8640, 480), 5);
        assert_eq!(timeline.seq(9120, 480), 6);
    }

    #[test]
    fn the_timeline_counts_lost_and_reordered_frames() {
        let mut timeline = Timeline::new();
        assert_eq!(timeline.seq(0, 960), 0);
        assert_eq!(timeline.seq(2880, 960), 3);
        assert_eq!(timeline.seq(960, 960), 1);
        assert_eq!(timeline.seq(2880, 960), 3);
    }

    #[test]
    fn a_disabled_handle_never_reports_a_call() {
        let (handle, _events) = spawn(None, None);
        assert!(!handle.available());
        assert_eq!(handle.phase(), CallPhase::Idle);
        handle.set_muted(true);
        handle.hangup();
        handle.push_uplink(&[0; 32]);
        assert_eq!(handle.phase(), CallPhase::Idle);
    }

    #[test]
    fn the_handle_tracks_mute_and_uplink_immediately() {
        let (handle, _events) = spawn(None, None);
        assert!(!handle.muted());
        handle.set_muted(true);
        assert!(handle.muted());
        handle.set_muted(false);
        assert!(!handle.muted());
    }

    #[tokio::test]
    async fn a_disconnect_noticed_while_sending_the_microphone_ends_the_media() {
        let (peer, _caller) = crate::rtc::tests::connected_pair().await;
        let mut media = new_media(peer).unwrap();
        let now = Instant::now();
        assert!(media.uplink(&[0; crate::UPLINK_CHUNK], now));
        let lost = (1..=60)
            .map(|second| now + Duration::from_secs(second))
            .any(|later| !media.uplink(&[0; crate::UPLINK_CHUNK], later));
        assert!(lost, "the disconnect was dropped");
    }

    struct FakeServer {
        url: String,
        requests: Rc<RefCell<Vec<(String, String, Instant)>>>,
        watch: Rc<RefCell<Vec<u8>>>,
    }

    impl FakeServer {
        async fn start(silent: &'static [&'static str], keep_watch_open: bool) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Rc::new(RefCell::new(Vec::new()));
            let watch = Rc::new(RefCell::new(Vec::new()));
            let (seen, events) = (Rc::clone(&requests), Rc::clone(&watch));
            tokio::task::spawn_local(async move {
                loop {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let (seen, events) = (Rc::clone(&seen), Rc::clone(&events));
                    tokio::task::spawn_local(async move {
                        let (method, body) = read_request(&mut stream).await;
                        seen.borrow_mut()
                            .push((method.clone(), body, Instant::now()));
                        if silent.contains(&method.as_str()) {
                            return std::future::pending().await;
                        }
                        let reply = if method == "Watch" {
                            let mut reply = b"HTTP/1.1 200 OK\r\nconnection: close\r\n\
                                content-type: application/connect+json\r\n\r\n"
                                .to_vec();
                            reply.extend_from_slice(&events.borrow());
                            reply
                        } else {
                            b"HTTP/1.1 200 OK\r\nconnection: close\r\n\
                                content-type: application/json\r\ncontent-length: 2\r\n\r\n{}"
                                .to_vec()
                        };
                        stream.write_all(&reply).await.unwrap();
                        if method == "Watch" && keep_watch_open {
                            std::future::pending::<()>().await;
                        }
                    });
                }
            });
            Self {
                url,
                requests,
                watch,
            }
        }

        fn send(&self, event: &str) {
            let mut watch = self.watch.borrow_mut();
            watch.push(0);
            watch.extend_from_slice(&u32::try_from(event.len()).unwrap().to_be_bytes());
            watch.extend_from_slice(event.as_bytes());
        }

        fn config(&self) -> CallConfig {
            let dir = std::env::temp_dir().join(format!(
                "pulsar-call-server-{}-{}",
                std::process::id(),
                self.url.rsplit(':').next().unwrap()
            ));
            let token = dir.join("token");
            crate::config::write_token(&token, "secret").unwrap();
            let config = CallConfig::load(&self.url, &token, None).unwrap().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            config
        }

        fn times(&self, method: &str) -> Vec<Instant> {
            self.requests
                .borrow()
                .iter()
                .filter(|(name, ..)| name == method)
                .map(|(.., at)| *at)
                .collect()
        }

        fn body(&self, method: &str) -> Option<String> {
            self.requests
                .borrow()
                .iter()
                .find(|(name, ..)| name == method)
                .map(|(_, body, _)| body.clone())
        }
    }

    async fn read_request(stream: &mut tokio::net::TcpStream) -> (String, String) {
        let mut data = Vec::new();
        loop {
            let mut chunk = [0; 4096];
            let n = stream.read(&mut chunk).await.unwrap();
            data.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&data).to_ascii_lowercase();
            let Some((head, body)) = text.split_once("\r\n\r\n") else {
                assert!(n > 0, "request cut short");
                continue;
            };
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map(|value| value.parse::<usize>().unwrap());
            if n > 0 && !length.map_or_else(|| body.ends_with("0\r\n\r\n"), |l| body.len() >= l) {
                continue;
            }
            let raw = String::from_utf8_lossy(&data).into_owned();
            let path = raw.split(' ').nth(1).unwrap();
            let method = path.rsplit('/').next().unwrap().to_owned();
            return (method, raw.split_once("\r\n\r\n").unwrap().1.to_owned());
        }
    }

    const RINGING: &str = r#"{"call":{"call":{"id":"c1","state":"CALL_STATE_RINGING"}}}"#;

    async fn with_session<T>(
        server: &FakeServer,
        test: impl AsyncFnOnce(UnboundedSender<Cmd>, UnboundedReceiver<CallEvent>) -> T,
    ) -> T {
        let signaling = Signaling::new(&server.config(), Duration::from_millis(300)).unwrap();
        let (events, events_rx) = unbounded_channel();
        let (commands, mut commands_rx) = unbounded_channel();
        let downlink: Arc<dyn Downlink> = Arc::new(FakeDownlink::default());
        let ctx = Ctx {
            signaling: &signaling,
            events: &events,
            phase: &Rc::new(Cell::new(CallPhase::Idle)),
            downlink: &downlink,
        };
        let mut backoff = RECONNECT_MIN;
        tokio::select! {
            result = session(&ctx, &mut commands_rx, &mut backoff) => {
                panic!("the session ended: {result:?}")
            }
            value = tokio::time::timeout(Duration::from_secs(10), test(commands, events_rx)) => {
                value.expect("the session is stuck")
            }
        }
    }

    async fn requested(server: &FakeServer, method: &str) -> String {
        loop {
            if let Some(body) = server.body(method) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_hangup_ends_the_call_before_a_silent_server_answers() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = FakeServer::start(&["Hangup"], true).await;
                server.send(RINGING);
                with_session(&server, async |commands, mut events| {
                    assert!(matches!(
                        events.recv().await,
                        Some(CallEvent::Incoming { .. })
                    ));
                    commands.send(Cmd::Hangup).unwrap();
                    assert_eq!(events.recv().await, Some(CallEvent::Ended));
                    assert_eq!(server.times("Hangup").len(), 0);
                    requested(&server, "Hangup").await;
                })
                .await;
            })
            .await;
    }

    #[tokio::test]
    async fn an_unanswered_answer_ends_the_call_and_tells_the_server() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = FakeServer::start(&["Answer"], true).await;
                server.send(RINGING);
                with_session(&server, async |_commands, mut events| {
                    assert!(matches!(
                        events.recv().await,
                        Some(CallEvent::Incoming { .. })
                    ));
                    assert_eq!(events.recv().await, Some(CallEvent::Ended));
                    let hangup = requested(&server, "Hangup").await;
                    assert!(hangup.contains("END_REASON_UNREACHABLE"), "{hangup}");
                })
                .await;
            })
            .await;
    }

    #[tokio::test]
    async fn a_session_that_opened_resets_the_reconnect_delay() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = FakeServer::start(&[], false).await;
                let (_commands, commands_rx) = unbounded_channel();
                let (events, _events_rx) = unbounded_channel();
                let service = run(
                    server.config(),
                    Arc::new(FakeDownlink::default()),
                    commands_rx,
                    events,
                    Rc::new(Cell::new(CallPhase::Idle)),
                );
                let _ = tokio::time::timeout(Duration::from_millis(2_800), service).await;
                assert_eq!(server.times("Watch").len(), 3);
            })
            .await;
    }
}
