use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use pulsar_audio::Outcome;
use pulsar_audio::endpoint::EndpointPrior;
use pulsar_bt::{BtAction, BtEvent, BtState, Playback};
use pulsar_clock::{ClockFace, ClockMusicStyle};
use pulsar_core::{MusicFrame, UiState};
use pulsar_esphome::{
    AnnounceRequest, ApiEvent, BinarySensorId, ButtonEvent, ButtonId, LightState,
    MediaCommandRequest, MediaState, NumberId, SelectId, SensorId, SwitchId, TextId, TextSensorId,
    TimerEvent, TimerInfo, UpdateCommand, UpdateState, VaEvent,
};
use pulsar_hw::{CaseColor, Effect, MusicStyle, Rgb, VoiceColor};
use pulsar_media::{Channel, PlayId, PlayState};
use pulsar_metrics::{EndedBy, PipelineResult, RunKind};
use pulsar_sendspin::Transport;
use pulsar_update::{Release, RequestId, UpdateError, UpdateEvent, Version};
use tokio::sync::mpsc::unbounded_channel;

use super::listening::RunStart;
use super::ports::{
    Arbiter, Bluetooth, Call, Clock, Display, Frontend, HaLink, Leds, Mdns, Mixer, Player, Radio,
    Sendspin, Updater,
};
use super::wake::ClaimToken;
use super::{
    Controller, Pending, RunMetric, Tk, local_endpointing_choice, motion_access_choice, wiring,
};
use crate::settings::Store;
use crate::version::VERSION;

#[derive(Default)]
struct Rec {
    calls: RefCell<Vec<String>>,
}

impl Rec {
    fn push(&self, call: String) {
        self.calls.borrow_mut().push(call);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }
}

struct FakeCall {
    rec: Rc<Rec>,
    phase: Rc<Cell<pulsar_call::CallPhase>>,
    muted: Rc<Cell<bool>>,
}

impl Call for FakeCall {
    fn phase(&self) -> pulsar_call::CallPhase {
        self.phase.get()
    }

    fn muted(&self) -> bool {
        self.muted.get()
    }

    fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        self.rec.push(format!("call.set_muted {muted}"));
    }

    fn hangup(&self) {
        self.rec.push("call.hangup".into());
    }

    fn push_uplink(&self, pcm: &[i16]) {
        self.rec.push(format!("call.uplink {}", pcm.len()));
    }
}

struct FakePlayer {
    rec: Rc<Rec>,
    music: Rc<Cell<PlayState>>,
    next: Cell<u64>,
}

impl Player for FakePlayer {
    fn play(&self, ch: Channel, urls: Vec<String>) -> PlayId {
        let id = PlayId(self.next.get() + 1);
        self.next.set(id.0);
        self.rec.push(format!("player.play {ch:?} {urls:?}"));
        id
    }

    fn pause(&self, ch: Channel) {
        self.rec.push(format!("player.pause {ch:?}"));
    }

    fn resume(&self, ch: Channel) {
        self.rec.push(format!("player.resume {ch:?}"));
    }

    fn stop(&self, ch: Channel) {
        self.rec.push(format!("player.stop {ch:?}"));
    }

    fn state(&self, ch: Channel) -> PlayState {
        if ch == Channel::Music {
            self.music.get()
        } else {
            PlayState::Idle
        }
    }

    fn set_channel_gain(&self, ch: Channel, gain: f32) {
        self.rec.push(format!("player.gain {ch:?} {gain}"));
    }

    fn stop_music_before(&self, order: u64) -> Option<PlayId> {
        self.rec.push(format!("player.stop_music_before {order}"));
        None
    }

    fn play_idle_announce(&self, url: String) -> Option<PlayId> {
        let id = PlayId(self.next.get() + 1);
        self.next.set(id.0);
        self.rec.push(format!(
            "player.play_idle_announce {}",
            url.starts_with("/proc/self/fd/")
        ));
        Some(id)
    }

    fn stop_announce(&self, id: PlayId) {
        self.rec.push(format!("player.stop_announce {}", id.0));
    }
}

struct FakeMixer {
    rec: Rc<Rec>,
}

impl Mixer for FakeMixer {
    fn available(&self) -> bool {
        true
    }

    fn volume(&self) -> f32 {
        0.5
    }

    fn set_volume(&mut self, v: f32) {
        self.rec.push(format!("mixer.volume {v}"));
    }

    fn set_muted(&mut self, m: bool) {
        self.rec.push(format!("mixer.muted {m}"));
    }
}

struct FakeHa {
    rec: Rc<Rec>,
    subscribed: Rc<Cell<bool>>,
    run: Cell<u64>,
}

impl HaLink for FakeHa {
    fn voice_subscribed(&self) -> bool {
        self.subscribed.get()
    }

    fn voice_request_start(&self, phrase: &str) -> u64 {
        let run = self.run.get() + 1;
        self.run.set(run);
        self.rec.push(format!("ha.voice_start {run} '{phrase}'"));
        run
    }

    fn voice_request_stop(&self) {
        self.rec.push("ha.voice_stop".into());
    }

    fn voice_send_audio(&self, pcm: Vec<i16>) {
        self.rec.push(format!("ha.audio {}", pcm.len()));
    }

    fn voice_send_audio_end(&self) {
        self.rec.push("ha.audio_end".into());
    }

    fn voice_announce_finished(&self, success: bool) {
        self.rec.push(format!("ha.announce_finished {success}"));
    }

    fn voice_answer_finished(&self, success: bool) {
        self.rec.push(format!("ha.answer_finished {success}"));
    }

    fn set_active_wake_words(&self, ids: Vec<String>) {
        self.rec.push(format!("ha.active_wake_words {ids:?}"));
    }

    fn mdns_txt(&self) -> Vec<String> {
        Vec::new()
    }

    fn publish_media(&self, st: MediaState, volume: f32, muted: bool) {
        self.rec
            .push(format!("publish_media {st:?} {volume} {muted}"));
    }

    fn publish_switch(&self, id: SwitchId, on: bool) {
        self.rec.push(format!("publish_switch {id:?} {on}"));
    }

    fn publish_binary_sensor(&self, id: BinarySensorId, on: bool) {
        self.rec.push(format!("publish_binary {id:?} {on}"));
    }

    fn publish_sensor(&self, id: SensorId, v: f32) {
        self.rec.push(format!("publish_sensor {id:?} {v}"));
    }

    fn publish_number(&self, id: NumberId, v: f32) {
        self.rec.push(format!("publish_number {id:?} {v}"));
    }

    fn publish_text(&self, id: TextId, s: &str) {
        self.rec.push(format!("publish_text {id:?} '{s}'"));
    }

    fn publish_select(&self, id: SelectId, s: &str) {
        self.rec.push(format!("publish_select {id:?} '{s}'"));
    }

    fn publish_text_sensor(&self, id: TextSensorId, s: &str) {
        self.rec.push(format!("publish_text_sensor {id:?} '{s}'"));
    }

    fn publish_light(&self, st: &LightState) {
        self.rec.push(format!("publish_light {st:?}"));
    }

    fn fire_button(&self, event: ButtonEvent) {
        self.rec.push(format!("fire_button {event:?}"));
    }

    fn publish_update(&self, st: &UpdateState) {
        self.rec
            .push(format!("publish_update {}", st.latest_version));
    }
}

struct FakeFrontend {
    rec: Rc<Rec>,
}

impl Frontend for FakeFrontend {
    fn set_model(&self, dir: PathBuf) {
        self.rec.push(format!("frontend.model {}", dir.display()));
    }

    fn set_detection(&self, on: bool) {
        self.rec.push(format!("frontend.detection {on}"));
    }

    fn set_custom_wake(&self, on: bool) {
        self.rec.push(format!("frontend.custom_wake {on}"));
    }

    fn set_commands(&self, on: bool) {
        self.rec.push(format!("frontend.commands {on}"));
    }

    fn set_streaming(&self, on: bool) {
        self.rec.push(format!("frontend.streaming {on}"));
    }

    fn wake_handled(&self) {
        self.rec.push("frontend.wake_handled".into());
    }

    fn set_preroll(&self, on: bool) {
        self.rec.push(format!("frontend.preroll {on}"));
    }

    fn set_music_analysis(&self, on: bool) {
        self.rec.push(format!("frontend.music_analysis {on}"));
    }

    fn set_mic_gain(&self, db: u32) {
        self.rec.push(format!("frontend.mic_gain {db}"));
    }

    fn set_wake_recording(&self, on: bool) {
        self.rec.push(format!("frontend.wake_recording {on}"));
    }

    fn set_wake_dry_run(&self, on: bool) {
        self.rec.push(format!("frontend.wake_dry_run {on}"));
    }

    fn wake_missed(&self) {
        self.rec.push("frontend.wake_missed".into());
    }

    fn wake_event_outcome(&self, id: &str, outcome: Outcome, stt_text: Option<&str>) {
        self.rec
            .push(format!("frontend.outcome {id} {outcome:?} {stt_text:?}"));
    }

    fn wake_event_false_alarm(&self) {
        self.rec.push("frontend.false_alarm".into());
    }
}

struct FakeArbiter {
    rec: Rc<Rec>,
    ok: Rc<Cell<bool>>,
    next: Rc<Cell<u64>>,
}

impl Arbiter for FakeArbiter {
    fn ok(&self) -> bool {
        self.ok.get()
    }

    fn claim(&self, wake: &str, level_db: f32, busy: bool, decide: bool) -> ClaimToken {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.rec.push(format!(
            "arbiter.claim '{wake}' {level_db} busy={busy} decide={decide}"
        ));
        ClaimToken(id)
    }

    fn cancel(&self) {
        self.rec.push("arbiter.cancel".into());
    }
}

struct FakeLeds {
    rec: Rc<Rec>,
}

impl Leds for FakeLeds {
    fn set_ui_state(&self, s: UiState) {
        self.rec.push(format!("leds.ui {s:?}"));
    }

    fn set_muted(&self, muted: bool) {
        self.rec.push(format!("leds.muted {muted}"));
    }

    fn set_bt_pairing(&self, pairing: bool) {
        self.rec.push(format!("leds.bt_pairing {pairing}"));
    }

    fn show_bt_link(&self, connected: bool) {
        self.rec.push(format!("leds.bt_link {connected}"));
    }

    fn set_user_light(&self, on: bool, color: Rgb, brightness: f32, effect: Effect, ms: u32) {
        self.rec.push(format!(
            "leds.light {on} {color:?} {brightness} {effect:?} {ms}"
        ));
    }

    fn show_volume(&self, v: f32) {
        self.rec.push(format!("leds.volume {v}"));
    }

    fn set_ambient_lux(&self, lux: f32) {
        self.rec.push(format!("leds.lux {lux}"));
    }

    fn show_timer_started(&self) {
        self.rec.push("leds.timer_started".into());
    }

    fn show_temporary(&self, effect: Effect, color: Rgb, seconds: i32) {
        self.rec
            .push(format!("leds.temporary {effect:?} {color:?} {seconds}"));
    }

    fn clear_temporary(&self) {
        self.rec.push("leds.clear_temporary".into());
    }

    fn set_voice_indication(&self, on: bool) {
        self.rec.push(format!("leds.voice_indication {on}"));
    }

    fn set_voice_color(&self, color: VoiceColor) {
        self.rec.push(format!("leds.voice_color {color:?}"));
    }

    fn set_speed(&self, k: f32) {
        self.rec.push(format!("leds.speed {k}"));
    }

    fn set_music_style(&self, style: MusicStyle) {
        self.rec.push(format!("leds.music_style {style:?}"));
    }

    fn set_media_playing(&self, playing: bool) {
        self.rec.push(format!("leds.media {playing}"));
    }

    fn music_frame(&self, _f: MusicFrame, from_sendspin: bool) {
        self.rec.push(format!("leds.music_frame {from_sendspin}"));
    }

    fn set_case_color(&self, color: CaseColor) {
        self.rec.push(format!("leds.case_color {color:?}"));
    }
}

struct FakeClock {
    rec: Rc<Rec>,
}

impl Clock for FakeClock {
    fn set_enabled(&self, on: bool) {
        self.rec.push(format!("clock.enabled {on}"));
    }

    fn set_brightness(&self, b: f32) {
        self.rec.push(format!("clock.brightness {b}"));
    }

    fn set_ambient_lux(&self, lux: f32) {
        self.rec.push(format!("clock.lux {lux}"));
    }

    fn set_auto_brightness(&self, on: bool) {
        self.rec.push(format!("clock.auto_brightness {on}"));
    }

    fn set_colon_blink(&self, on: bool) {
        self.rec.push(format!("clock.colon_blink {on}"));
    }

    fn set_timer(&self, ms_left: i64, running: bool) {
        self.rec.push(format!("clock.timer {ms_left} {running}"));
    }

    fn flash_number(&self, value: i32) {
        self.rec.push(format!("clock.flash {value}"));
    }

    fn show_code(&self, digits: String) {
        self.rec.push(format!("clock.code '{digits}'"));
    }

    fn clear_code(&self) {
        self.rec.push("clock.clear_code".into());
    }

    fn set_text(&self, utf8: String) {
        self.rec.push(format!("clock.text '{utf8}'"));
    }

    fn set_face(&self, face: ClockFace) {
        self.rec.push(format!("clock.face {face:?}"));
    }

    fn set_scroll_ms(&self, ms: i32) {
        self.rec.push(format!("clock.scroll {ms}"));
    }

    fn show_temporary_text(&self, utf8: String, seconds: i32) {
        self.rec.push(format!("clock.tmp_text '{utf8}' {seconds}"));
    }

    fn show_temporary_face(&self, face: ClockFace, seconds: i32) {
        self.rec.push(format!("clock.tmp_face {face:?} {seconds}"));
    }

    fn set_ui_state(&self, s: UiState) {
        self.rec.push(format!("clock.ui {s:?}"));
    }

    fn set_voice_indication(&self, on: bool) {
        self.rec.push(format!("clock.voice_indication {on}"));
    }

    fn play(&self, s: pulsar_core::ClockShot) {
        self.rec.push(format!("clock.play {s:?}"));
    }

    fn set_updating(&self, on: bool) {
        self.rec.push(format!("clock.updating {on}"));
    }

    fn set_music_style(&self, style: ClockMusicStyle) {
        self.rec.push(format!("clock.music_style {style:?}"));
    }

    fn set_media_playing(&self, playing: bool) {
        self.rec.push(format!("clock.media {playing}"));
    }

    fn music_frame(&self, _f: MusicFrame, from_sendspin: bool) {
        self.rec.push(format!("clock.music_frame {from_sendspin}"));
    }
}

const INSTALL: RequestId = RequestId(7);

struct FakeUpdater {
    rec: Rc<Rec>,
}

impl Updater for FakeUpdater {
    fn busy(&self) -> bool {
        false
    }

    fn check(&self) -> Option<RequestId> {
        None
    }

    fn install(&self, release: Release, binary: PathBuf) -> Option<RequestId> {
        self.rec.push(format!(
            "updater.install {} {}",
            release.version(),
            binary.display()
        ));
        Some(INSTALL)
    }

    fn add_extra_asset(&self, name: &str, path: PathBuf) {
        self.rec
            .push(format!("updater.asset {name} {}", path.display()));
    }
}

struct FakeSendspin {
    rec: Rc<Rec>,
    streaming: Rc<Cell<bool>>,
    connected: Rc<Cell<bool>>,
    offers: Rc<Cell<bool>>,
}

impl Sendspin for FakeSendspin {
    fn streaming(&self) -> bool {
        self.streaming.get()
    }

    fn connected(&self) -> bool {
        self.connected.get()
    }

    fn set_duck_gain(&self, g: f32) {
        self.rec.push(format!("sendspin.gain {g}"));
    }

    fn report_volume(&self, volume: f32, muted: bool) {
        self.rec.push(format!("sendspin.volume {volume} {muted}"));
    }

    fn transport(&self, t: Transport) -> bool {
        self.rec.push(format!("sendspin.transport {t:?}"));
        self.offers.get()
    }

    fn yield_to_local(&self) {
        self.rec.push("sendspin.yield".into());
    }

    fn pause_for_bluetooth(&self) {
        self.rec.push("sendspin.pause_for_bluetooth".into());
    }

    fn confirm_pairing_window(&self) {
        self.rec.push("sendspin.pairing".into());
    }

    fn goodbye_restart(&self) {
        self.rec.push("sendspin.goodbye".into());
    }
}

struct FakeBluetooth {
    rec: Rc<Rec>,
    state: Rc<RefCell<BtState>>,
}

impl Bluetooth for FakeBluetooth {
    fn state(&self) -> BtState {
        self.state.borrow().clone()
    }

    fn playing(&self) -> bool {
        let state = self.state.borrow();
        state.admitted && state.playback == Some(Playback::Playing)
    }

    fn set_enabled(&self, on: bool) {
        self.state.borrow_mut().enabled = on;
        self.rec.push(format!("bt.enabled {on}"));
    }

    fn avr(&self, action: BtAction) {
        self.rec.push(format!("bt.avr {action:?}"));
    }

    fn set_gain(&self, gain: f32) {
        self.rec.push(format!("bt.gain {gain}"));
    }

    fn preempt_before(&self, order: u64) {
        self.rec.push(format!("bt.preempt_before {order}"));
    }

    fn admit(&self, starts: u64) {
        self.rec.push(format!("bt.admit {starts}"));
    }
}

struct FakeMdns;

impl Mdns for FakeMdns {
    fn set_txt(&self, _service: &str, _txt: Vec<String>) {}
}

struct FakeRadio;

impl Radio for FakeRadio {
    fn mode(&self) -> pulsar_zigbee::Mode {
        pulsar_zigbee::Mode::Off
    }

    fn flashing(&self) -> bool {
        false
    }

    fn status(&self) -> String {
        "router: joined 0x0001".into()
    }

    fn join(&self) {}

    fn leave(&self) {}
}

struct Fixture {
    c: Controller,
    rec: Rc<Rec>,
    dir: PathBuf,
    music: Rc<Cell<PlayState>>,
    streaming: Rc<Cell<bool>>,
    connected: Rc<Cell<bool>>,
    offers: Rc<Cell<bool>>,
    subscribed: Rc<Cell<bool>>,
    arb_ok: Rc<Cell<bool>>,
    call_phase: Rc<Cell<pulsar_call::CallPhase>>,
    call_muted: Rc<Cell<bool>>,
    bt: Rc<RefCell<BtState>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    fn path(&self) -> PathBuf {
        self.dir.join("state.conf")
    }

    fn calls(&self) -> Vec<String> {
        self.rec.take()
    }
}

fn controller() -> Fixture {
    build(None, false)
}

fn controller_with_radio() -> Fixture {
    build(Some(Box::new(FakeRadio)), false)
}

fn controller_with_bluetooth() -> Fixture {
    build(None, true)
}

fn controller_after_update(attempt: &str) -> Fixture {
    build_with(None, false, |store| store.update_attempt = attempt.into())
}

fn build(radio: Option<Box<dyn Radio>>, bluetooth: bool) -> Fixture {
    build_with(radio, bluetooth, |_| {})
}

fn build_with(
    radio: Option<Box<dyn Radio>>,
    bluetooth: bool,
    prepare: impl FnOnce(&mut Store),
) -> Fixture {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "pulsar-controller-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let rec = Rc::new(Rec::default());
    let music = Rc::new(Cell::new(PlayState::Idle));
    let streaming = Rc::new(Cell::new(false));
    let connected = Rc::new(Cell::new(false));
    let offers = Rc::new(Cell::new(true));
    let subscribed = Rc::new(Cell::new(false));
    let arb_ok = Rc::new(Cell::new(false));
    let arb_next = Rc::new(Cell::new(0));
    let call_phase = Rc::new(Cell::new(pulsar_call::CallPhase::Idle));
    let call_muted = Rc::new(Cell::new(false));
    let bt = Rc::new(RefCell::new(BtState {
        status: "off".into(),
        ..BtState::default()
    }));
    let model = pulsar_model::profile_from_compatible(b"yandex,cucumber\0").unwrap();
    let mut store = Store::load(dir.join("state.conf"));
    prepare(&mut store);
    let wired = wiring::Wired {
        deps: super::ports::Deps {
            sendspin: Some(Box::new(FakeSendspin {
                rec: rec.clone(),
                streaming: streaming.clone(),
                connected: connected.clone(),
                offers: offers.clone(),
            })),
            radio,
            bluetooth: bluetooth.then(|| {
                Box::new(FakeBluetooth {
                    rec: rec.clone(),
                    state: bt.clone(),
                }) as Box<dyn Bluetooth>
            }),
            updater: Box::new(FakeUpdater { rec: rec.clone() }),
            arbiter: Box::new(FakeArbiter {
                rec: rec.clone(),
                ok: arb_ok.clone(),
                next: arb_next,
            }),
            _input: None,
            display: Display {
                clock: Box::new(FakeClock { rec: rec.clone() }),
                leds: Box::new(FakeLeds { rec: rec.clone() }),
            },
            mixer: Box::new(FakeMixer { rec: rec.clone() }),
            player: Box::new(FakePlayer {
                rec: rec.clone(),
                music: music.clone(),
                next: Cell::new(0),
            }),
            frontend: Box::new(FakeFrontend { rec: rec.clone() }),
            mdns: Some(Box::new(FakeMdns)),
            ha: Box::new(FakeHa {
                rec: rec.clone(),
                subscribed: subscribed.clone(),
                run: Cell::new(0),
            }),
            call: Box::new(FakeCall {
                rec: rec.clone(),
                phase: call_phase.clone(),
                muted: call_muted.clone(),
            }),
        },
        rx: super::Rx {
            api: Some(unbounded_channel().1),
            frontend: Some(unbounded_channel().1),
            player: Some(unbounded_channel().1),
            arbiter: Some(unbounded_channel().1),
            input: None,
            lux: None,
            sendspin: Some(unbounded_channel().1),
            zigbee: None,
            bluetooth: None,
            updater: Some(unbounded_channel().1),
            call: Some(unbounded_channel().1),
        },
        term: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap(),
        int: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).unwrap(),
        model,
        store,
        media: super::media::Policy::new(&model.volume, 1.0),
        applied_tz: String::new(),
        hw_mic_muted: false,
        persist_on_start: false,
        motion_access: pulsar_motion::SharedAccess::default(),
    };
    let c = Controller::new(wired);
    Fixture {
        c,
        rec,
        dir,
        music,
        streaming,
        connected,
        offers,
        subscribed,
        arb_ok,
        call_phase,
        call_muted,
        bt,
    }
}

async fn run_for(f: &mut Fixture, period: Duration) {
    assert!(
        tokio::time::timeout(period, f.c.run()).await.is_err(),
        "controller exited"
    );
}

#[tokio::test(start_paused = true)]
async fn update_marker_outlives_the_rollback_window() {
    let mut f = controller_after_update(VERSION);
    run_for(&mut f, Duration::from_secs(299)).await;
    assert_eq!(f.c.st.update_attempt, VERSION);
    run_for(&mut f, Duration::from_secs(3)).await;
    assert_eq!(f.c.st.update_attempt, "");
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(text.contains("\nupdate_attempt=\n"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn stable_run_keeps_the_marker_of_another_release() {
    let mut f = controller_after_update("v9.9.9");
    run_for(&mut f, Duration::from_secs(400)).await;
    assert_eq!(f.c.st.update_attempt, "v9.9.9");

    let mut f = controller_after_update(VERSION);
    f.c.st.update_attempt = "v9.9.9".into();
    run_for(&mut f, Duration::from_secs(400)).await;
    assert_eq!(f.c.st.update_attempt, "v9.9.9");
}

fn checked_release(version: &str) -> UpdateEvent {
    let version = Version::parse(version).unwrap();
    UpdateEvent::Checked {
        id: RequestId(1),
        result: Ok(Release::new(
            version,
            String::new(),
            String::new(),
            Vec::new(),
        )),
    }
}

fn installs(f: &Fixture) -> usize {
    let calls = f.calls();
    calls
        .iter()
        .filter(|c| c.starts_with("updater.install"))
        .count()
}

#[tokio::test]
async fn an_automatic_update_waits_for_the_end_of_a_call() {
    let mut f = controller();
    assert!(f.c.idle_for_update());
    f.c.call_active = true;
    assert!(!f.c.idle_for_update());
}

#[tokio::test]
async fn a_failed_install_puts_back_the_mark_of_a_rolled_back_release() {
    for mark in ["v99.0.0", "v98.0.0", ""] {
        let mut f = controller_after_update(mark);
        f.c.on_updater(checked_release("v99.0.0"));
        f.c.on_api(ApiEvent::Update(UpdateCommand::Install));
        assert_eq!(installs(&f), 1);
        assert_eq!(f.c.st.update_attempt, "v99.0.0");
        f.c.on_updater(UpdateEvent::Installed {
            id: INSTALL,
            result: Err(UpdateError::Retry("connection reset".into())),
        });
        assert_eq!(f.c.st.update_attempt, mark);
    }
}

#[tokio::test]
async fn an_install_cut_short_by_the_exit_puts_back_the_mark() {
    let mut f = controller_after_update("v99.0.0");
    f.c.on_updater(checked_release("v99.0.0"));
    f.c.on_api(ApiEvent::Update(UpdateCommand::Install));
    f.c.settle_interrupted_update();
    assert_eq!(f.c.st.update_attempt, "v99.0.0");
}

#[tokio::test]
async fn a_media_announcement_counts_as_started() {
    let started = || {
        let text =
            pulsar_metrics::global().render(&pulsar_metrics::system::SystemSample::default());
        let line = text
            .lines()
            .find(|l| {
                l.starts_with("pulsar_playback_started_total") && l.contains("media_announce")
            })
            .unwrap()
            .to_owned();
        line.rsplit(' ').next().unwrap().parse::<u64>().unwrap()
    };
    let before = started();
    let mut f = controller();
    f.c.on_api(ApiEvent::MediaCommand(MediaCommandRequest {
        command: None,
        volume: None,
        media_url: Some("http://192.0.2.1/a.mp3".into()),
        announcement: Some(true),
    }));
    assert!(started() > before);
}

#[tokio::test]
async fn a_timer_rings_when_home_assistant_never_reports_its_end() {
    let mut f = controller();
    let info = TimerInfo {
        event: TimerEvent::Started,
        id: "a".into(),
        name: "tea".into(),
        total_seconds: 10,
        seconds_left: 10,
        is_active: true,
    };
    let past = pulsar_core::now_ms() - 60_000;
    f.c.timers_ha.on_event(info.clone(), past);
    f.c.on_timer(Tk::TimerTick);
    assert!(f.c.timers_ha.ringing());
    f.c.stop_timer_ring();
    f.c.on_api(ApiEvent::Timer(TimerInfo {
        event: TimerEvent::Finished,
        ..info
    }));
    assert!(!f.c.timers_ha.ringing());
}

#[tokio::test]
async fn mute_zeroes_the_gains_and_is_written_after_a_second() {
    let mut f = controller();
    f.calls();
    f.c.set_muted(true);
    assert!(f.c.st.muted);
    let calls = f.calls();
    assert!(calls.contains(&"mixer.muted true".to_owned()), "{calls:?}");
    assert!(
        calls.contains(&"player.gain Music 0".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"player.gain Announce 0".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"sendspin.gain 0".to_owned()), "{calls:?}");
    assert!(!f.path().exists());
    f.c.flush_settings();
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(text.contains("\nmuted=1\n"), "{text}");
    assert!(text.starts_with("volume2=0.5\n"), "{text}");
}

#[tokio::test]
async fn volume_feedback_unmutes_and_shows_the_rounded_level() {
    let mut f = controller();
    f.c.st.muted = true;
    f.calls();
    f.c.set_volume(0.4, true);
    assert!(!f.c.st.muted);
    let calls = f.calls();
    assert!(calls.contains(&"mixer.muted false".to_owned()), "{calls:?}");
    assert!(calls.contains(&"mixer.volume 0.4".to_owned()), "{calls:?}");
    assert!(calls.contains(&"leds.volume 0.4".to_owned()), "{calls:?}");
    assert!(calls.contains(&"clock.flash 40".to_owned()), "{calls:?}");
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("volume")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn announce_ducks_music_and_its_end_restores_the_gain() {
    let mut f = controller();
    f.music.set(PlayState::Playing);
    f.streaming.set(true);
    f.calls();
    f.c.on_api(ApiEvent::Announce(AnnounceRequest {
        media_id: "/a.mp3".into(),
        text: "hello".into(),
        preannounce_media_id: String::new(),
        start_conversation: false,
    }));
    assert!(f.c.session.announcing());
    let calls = f.calls();
    assert!(
        calls.contains(&"player.gain Music 0.15".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"sendspin.gain 0.15".to_owned()),
        "{calls:?}"
    );
    let seq = f.c.session.announce_id().expect("announcement is current");
    f.c.play_done(Pending::Announce { conv: false, seq }, true);
    assert!(!f.c.session.announcing());
    let calls = f.calls();
    assert!(
        calls.contains(&"player.gain Music 1".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn client_connected_publishes_entities_in_the_cpp_order() {
    let mut f = controller();
    f.calls();
    f.c.on_api(ApiEvent::ClientConnected {
        client_info: "test".into(),
    });
    let calls: Vec<String> = f
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("publish_"))
        .collect();
    let head = &calls[..calls
        .iter()
        .position(|c| c.starts_with("publish_light"))
        .expect("light published")];
    assert_eq!(
        head,
        &[
            "publish_media Idle 0.5 false",
            "publish_switch Microphones true",
            "publish_switch Clock true",
            "publish_switch ClockColonBlink true",
            "publish_switch ClockAutoBrightness true",
            "publish_switch AutoUpdate false",
            "publish_switch NearestAnswers false",
            "publish_switch VoiceIndication true",
            "publish_switch WakeSound true",
            "publish_switch WakePreroll true",
            "publish_switch WakeEventRecording true",
            "publish_switch WakeDryRun false",
            "publish_update unknown",
            "publish_binary HwMicMute false",
            "publish_number ClockBrightness 100",
            "publish_number ClockScroll 400",
            "publish_text ClockText ''",
            "publish_select ClockFace 'None'",
            "publish_number LedSpeed 1",
            "publish_number FollowupDuration 10",
            "publish_number AnnounceVolume 0",
            "publish_number MicGain 34",
            "publish_select MusicViz 'All styles'",
            "publish_select ClockMusic 'Off'",
            "publish_select CaseColor 'None'",
            "publish_select VoiceColor 'Violet'",
            "publish_select ThinkingSound 'Off'",
        ]
    );
    assert!(!calls.iter().any(|c| c.contains("Zigbee")), "{calls:?}");
}

#[tokio::test]
async fn client_connected_publishes_the_live_zigbee_status() {
    let mut f = controller_with_radio();
    assert!(f.c.entity.zigbee_status.is_empty());
    f.calls();
    f.c.on_api(ApiEvent::ClientConnected {
        client_info: "test".into(),
    });
    let calls = f.calls();
    assert!(
        calls.contains(&"publish_select ZigbeeMode 'Off'".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"publish_text_sensor Zigbee 'router: joined 0x0001'".to_owned()),
        "{calls:?}"
    );
    assert!(f.c.entity.zigbee_status.is_empty());
}

#[tokio::test]
async fn ha_commands_act_on_ports_and_are_written_late() {
    let mut f = controller();
    f.calls();
    f.c.on_api(ApiEvent::Switch(SwitchId::Clock, false));
    f.c.on_api(ApiEvent::Number(NumberId::LedSpeed, 2.0));
    f.c.on_api(ApiEvent::Select(SelectId::MusicViz, "Disco".into()));
    f.c.on_api(ApiEvent::Button(ButtonId::WakeMissed));
    let calls = f.calls();
    for want in [
        "clock.enabled false",
        "publish_switch Clock false",
        "leds.speed 2",
        "publish_number LedSpeed 2",
        "leds.music_style Disco",
        "publish_select MusicViz 'Disco'",
        "frontend.wake_missed",
    ] {
        assert!(
            calls.iter().any(|c| c == want),
            "missing {want:?} in {calls:?}"
        );
    }
    assert_eq!(f.c.st.music_viz, "Disco");
    assert!(!f.path().exists());
    f.c.flush_settings();
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(text.contains("\nclock_on=0\n"), "{text}");
    assert!(text.contains("\nled_speed=2\n"), "{text}");
    assert!(text.contains("\nmusic_viz=Disco\n"), "{text}");
}

#[tokio::test]
async fn mask_and_privacy_switches_write_at_once() {
    let mut f = controller();
    f.calls();
    f.c.on_api(ApiEvent::Switch(SwitchId::Microphones, false));
    assert!(f.path().exists());
    assert!(
        std::fs::read_to_string(f.path())
            .unwrap()
            .contains("\nmic_muted=1\n")
    );
    assert!(f.c.st.mic_muted);
    let calls = f.calls();
    assert!(
        calls.contains(&"publish_switch Microphones false".to_owned()),
        "{calls:?}"
    );
    assert!(!calls.contains(&"frontend.detection true".to_owned()));
    assert!(calls.contains(&"frontend.detection false".to_owned()));
}

#[tokio::test]
async fn hardware_mute_transition_table_publishes_the_real_state_and_led() {
    #[derive(Clone, Copy)]
    enum Step {
        Button(bool),
        Ha(bool),
    }
    #[derive(Debug)]
    struct Want {
        sw: bool,
        hw: bool,
        muted: bool,
    }
    use Step::{Button, Ha};
    let w = |sw, hw, muted| Want { sw, hw, muted };

    let scenarios: Vec<(&str, Vec<(Step, Want)>)> = vec![
        ("button on", vec![(Button(true), w(false, true, true))]),
        (
            "button on, HA on",
            vec![
                (Button(true), w(false, true, true)),
                (Ha(true), w(false, true, true)),
            ],
        ),
        (
            "button on, HA off, button off",
            vec![
                (Button(true), w(false, true, true)),
                (Ha(false), w(true, true, true)),
                (Button(false), w(false, false, false)),
            ],
        ),
        (
            "button on, HA on twice, button off",
            vec![
                (Button(true), w(false, true, true)),
                (Ha(true), w(false, true, true)),
                (Ha(true), w(false, true, true)),
                (Button(false), w(false, false, false)),
            ],
        ),
        (
            "button on, HA off, HA on under the latch, button off",
            vec![
                (Button(true), w(false, true, true)),
                (Ha(false), w(true, true, true)),
                (Ha(true), w(true, true, true)),
                (Button(false), w(false, false, false)),
            ],
        ),
        (
            "HA off then HA on",
            vec![
                (Ha(false), w(true, false, true)),
                (Ha(true), w(false, false, false)),
            ],
        ),
        (
            "HA off, button on, button off",
            vec![
                (Ha(false), w(true, false, true)),
                (Button(true), w(true, true, true)),
                (Button(false), w(false, false, false)),
            ],
        ),
        ("HA on alone", vec![(Ha(true), w(false, false, false))]),
        (
            "button on, button off",
            vec![
                (Button(true), w(false, true, true)),
                (Button(false), w(false, false, false)),
            ],
        ),
    ];

    for (name, steps) in scenarios {
        let mut f = controller();
        f.calls();
        for (i, (step, want)) in steps.iter().enumerate() {
            match step {
                Button(on) => f.c.on_input(pulsar_hw::InputEvent::Mute(*on)),
                Ha(on) => f.c.on_api(ApiEvent::Switch(SwitchId::Microphones, *on)),
            }
            let calls = f.calls();
            assert_eq!(f.c.st.mic_muted, want.sw, "{name}: step {i} stored mute");
            assert_eq!(f.c.hw_mic_muted, want.hw, "{name}: step {i} latch");
            let published = format!("publish_switch Microphones {}", !want.muted);
            assert!(
                calls.contains(&published),
                "{name}: step {i}: missing {published:?} in {calls:?}"
            );
            let led = format!("leds.muted {}", want.muted);
            assert!(
                calls.contains(&led),
                "{name}: step {i}: missing {led:?} in {calls:?}"
            );
            match step {
                Button(on) => assert!(
                    calls.contains(&format!("publish_binary HwMicMute {on}")),
                    "{name}: step {i}: binary sensor not published: {calls:?}"
                ),
                Ha(_) => assert!(
                    !calls
                        .iter()
                        .any(|c| c.starts_with("publish_binary HwMicMute")),
                    "{name}: step {i}: HA must not fake the latch: {calls:?}"
                ),
            }
        }
    }
}

#[tokio::test]
async fn client_connected_reports_the_hardware_mute_and_the_real_switch_state() {
    let mut f = controller();
    f.c.hw_mic_muted = true;
    f.calls();
    f.c.on_api(ApiEvent::ClientConnected {
        client_info: "test".into(),
    });
    let calls = f.calls();
    assert!(
        calls.contains(&"publish_binary HwMicMute true".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"publish_switch Microphones false".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn ha_timer_shows_rings_and_yields_to_speech() {
    let mut f = controller();
    f.calls();
    f.c.on_api(ApiEvent::Timer(TimerInfo {
        event: TimerEvent::Started,
        id: "a".into(),
        name: "tea".into(),
        total_seconds: 10,
        seconds_left: 10,
        is_active: true,
    }));
    let calls = f.calls();
    assert!(
        calls.contains(&"leds.timer_started".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"clock.timer 10000 true".to_owned()),
        "{calls:?}"
    );
    assert!(f.c.timers.is_set(Tk::TimerTick));

    f.c.on_api(ApiEvent::Timer(TimerInfo {
        event: TimerEvent::Finished,
        id: "a".into(),
        name: "tea".into(),
        total_seconds: 10,
        seconds_left: 0,
        is_active: false,
    }));
    assert!(f.c.timers_ha.ringing());
    let calls = f.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("timer")),
        "{calls:?}"
    );
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Button);
    let mut data = HashMap::new();
    data.insert("url".to_owned(), "/a.mp3".to_owned());
    f.c.on_voice_event(VaEvent::RunStart, &data);
    f.c.on_voice_event(VaEvent::TtsStart, &data);
    f.c.on_voice_event(VaEvent::TtsEnd, &data);
    f.calls();
    f.c.ring_timer();
    assert!(!f.calls().iter().any(|c| c.starts_with("player.play")));
    f.c.finish_interaction();
    f.c.resume_ring();
    assert!(
        f.calls()
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("timer"))
    );
    f.c.stop_timer_ring();
    assert!(!f.c.timers_ha.ringing());
}

#[tokio::test]
async fn owns_music_follows_sendspin_and_the_player() {
    let mut f = controller();
    f.streaming.set(true);
    f.calls();
    f.c.on_command("пауза");
    let calls = f.calls();
    assert!(
        calls.contains(&"sendspin.transport Pause".to_owned()),
        "{calls:?}"
    );
    assert!(
        !calls.contains(&"player.pause Music".to_owned()),
        "{calls:?}"
    );
    f.streaming.set(false);
    f.calls();
    f.c.on_command("пауза");
    let calls = f.calls();
    assert!(!calls.iter().any(|c| c.starts_with("player.")), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("sendspin.")),
        "{calls:?}"
    );
}

fn va(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn claim(station: &str, busy: bool, level_db: f32) -> pulsar_arbiter::Claim {
    pulsar_arbiter::Claim {
        station: station.to_owned(),
        wake: "alice".to_owned(),
        busy,
        level_db,
    }
}

fn with_arbitration(f: &mut Fixture) {
    f.subscribed.set(true);
    f.arb_ok.set(true);
    f.c.st.nearest_answers = true;
}

#[tokio::test]
async fn wake_claim_won_listens_and_answers_over_ha_endpoint() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.calls();
    f.c.on_wake("alice", -12.0, vec![7; 4], None, Some("hit-1".into()));
    let calls = f.calls();
    assert!(
        calls.contains(&"arbiter.claim 'ricardo' -12 busy=false decide=true".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.streaming true".to_owned()),
        "{calls:?}"
    );
    let id = f.c.wake.claim_id().unwrap();
    f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![9; 3]));
    f.calls();
    f.c.on_arbiter_decided(id, true, &claim("station-b", false, -12.0), 1);
    let calls = f.calls();
    assert!(
        calls.contains(&"ha.voice_start 1 'Рикардо'".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"ha.audio 4".to_owned()), "{calls:?}");
    assert!(calls.contains(&"ha.audio 3".to_owned()), "{calls:?}");
    assert_eq!(f.c.session.phase(), super::logic::Phase::Listening);

    let data = va(&[("url", "/a.mp3")]);
    f.c.on_voice_event(VaEvent::RunStart, &data);
    f.c.on_voice_event(VaEvent::SttVadEnd, &HashMap::new());
    assert_eq!(f.c.session.phase(), super::logic::Phase::Processing);
    let calls = f.calls();
    assert!(!calls.iter().any(|c| c == "ha.audio_end"), "{calls:?}");
    f.c.on_voice_event(
        VaEvent::SttEnd,
        &va(&[("text", "включи свет"), ("continue_conversation", "0")]),
    );
    f.c.on_voice_event(VaEvent::TtsStart, &HashMap::new());
    f.calls();
    f.c.on_voice_event(VaEvent::TtsEnd, &data);
    assert!(f.c.session.is_speaking());
    let dialog = f.c.session.current_id();
    f.c.play_done(Pending::Tts { dialog }, true);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(
        calls.contains(&"ha.answer_finished true".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.outcome hit-1 Answered Some(\"включи свет\")".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn claim_shows_listening_and_holds_the_command_spotter_during_music() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.music.set(PlayState::Playing);
    assert!(spotter(&mut f));
    f.c.on_wake("alice", -12.0, vec![0; 2], None, None);
    f.c.settle_commands();
    let calls = f.calls();
    assert!(calls.contains(&"leds.ui Listening".to_owned()), "{calls:?}");
    assert!(
        calls.contains(&"clock.ui Listening".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.commands false".to_owned()),
        "{calls:?}"
    );
    assert!(
        !calls.contains(&"frontend.commands true".to_owned()),
        "{calls:?}"
    );
}

fn music_gains(calls: &[String]) -> Vec<&str> {
    calls
        .iter()
        .filter_map(|c| c.strip_prefix("sendspin.gain "))
        .collect()
}

fn claiming_over_music() -> (Fixture, String, String, ClaimToken) {
    let mut f = controller();
    with_arbitration(&mut f);
    f.streaming.set(true);
    let full = f.c.media.music_gain(f.c.st.volume, false).to_string();
    f.calls();
    f.c.on_wake("alice", -12.0, vec![0; 2], None, None);
    let ducked = f.c.media.music_gain(f.c.st.volume, false).to_string();
    assert_ne!(full, ducked);
    assert_eq!(music_gains(&f.calls()), [ducked.as_str()]);
    let id = f.c.wake.claim_id().unwrap();
    (f, full, ducked, id)
}

#[tokio::test]
async fn a_won_claim_keeps_the_music_ducked_until_the_dialog_ends() {
    for peers in [0, 1] {
        let (mut f, full, _, id) = claiming_over_music();
        f.c.on_arbiter_decided(id, true, &claim("station-a", false, -12.0), peers);
        assert!(f.c.session.is_listening());
        assert!(music_gains(&f.calls()).is_empty());
        f.c.finish_interaction();
        assert_eq!(music_gains(&f.calls()), [full.as_str()]);
    }
}

#[tokio::test]
async fn a_lost_claim_restores_the_music() {
    let (mut f, full, _, id) = claiming_over_music();
    f.c.on_arbiter_decided(id, false, &claim("station-b", false, -10.0), 1);
    assert_eq!(music_gains(&f.calls()), [full.as_str()]);
}

#[tokio::test]
async fn a_claim_that_ends_without_a_dialog_restores_the_music() {
    let (mut f, full, _, _) = claiming_over_music();
    f.c.on_api(ApiEvent::Switch(SwitchId::Microphones, false));
    assert_eq!(music_gains(&f.calls()), [full.as_str()]);

    let (mut f, full, _, _) = claiming_over_music();
    f.c.on_arbiter_event(None);
    assert!(!f.c.wake.is_claiming());
    let calls = f.calls();
    assert_eq!(music_gains(&calls), [full.as_str()]);
    assert!(calls.contains(&"leds.ui Idle".to_owned()), "{calls:?}");

    let (mut f, full, _, id) = claiming_over_music();
    f.subscribed.set(false);
    f.c.on_arbiter_decided(id, true, &claim("station-a", false, -12.0), 0);
    assert!(!f.c.session.is_listening());
    assert_eq!(music_gains(&f.calls()), [full.as_str()]);
}

#[tokio::test]
async fn a_repeated_wake_does_not_release_the_duck_between_claims() {
    let (mut f, full, _, first) = claiming_over_music();
    f.c.on_wake("alice", -10.0, vec![1; 2], None, None);
    assert!(music_gains(&f.calls()).is_empty());
    f.c.on_arbiter_decided(first, false, &claim("station-b", false, -5.0), 1);
    assert!(music_gains(&f.calls()).is_empty(), "stale decision");
    let second = f.c.wake.claim_id().unwrap();
    f.c.on_arbiter_decided(second, false, &claim("station-b", false, -5.0), 1);
    assert_eq!(music_gains(&f.calls()), [full.as_str()]);
}

#[tokio::test]
async fn a_claim_during_a_duck_leaves_it_to_its_owner() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.streaming.set(true);
    let seq = f.c.session.start_announce();
    f.c.settle_audio();
    f.calls();
    f.c.on_wake("alice", -12.0, vec![0; 2], None, None);
    let id = f.c.wake.claim_id().unwrap();
    f.c.on_arbiter_decided(id, false, &claim("station-b", true, -10.0), 1);
    assert!(music_gains(&f.calls()).is_empty());
    f.c.play_done(Pending::MediaAnnounce { seq }, true);
    assert_eq!(music_gains(&f.calls()).len(), 1);
}

#[tokio::test]
async fn without_nearest_answers_the_duck_starts_with_the_dialog() {
    let mut f = controller();
    f.subscribed.set(true);
    f.arb_ok.set(true);
    f.c.st.nearest_answers = false;
    f.streaming.set(true);
    f.calls();
    f.c.on_wake("alice", -12.0, vec![0; 2], None, None);
    let calls = f.calls();
    assert!(!f.c.wake.is_claiming());
    assert!(f.c.session.is_listening());
    assert!(
        !calls.iter().any(|c| c.starts_with("arbiter.")),
        "{calls:?}"
    );
    assert_eq!(music_gains(&calls).len(), 1);
}

fn spotter(f: &mut Fixture) -> bool {
    f.c.settle_commands();
    f.calls();
    f.c.commands
}

fn play_then_pause(f: &mut Fixture) {
    f.connected.set(true);
    f.streaming.set(true);
    f.c.on_sendspin(pulsar_sendspin::SendspinEvent::Stream(true));
    f.c.settle_commands();
    f.streaming.set(false);
    f.c.on_sendspin(pulsar_sendspin::SendspinEvent::Stream(false));
    f.c.settle_commands();
}

async fn resume_window_closes_within(f: &mut Fixture, seconds: u64) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut closed = false;
    while let Ok(key) = tokio::time::timeout_at(deadline, f.c.timers.next()).await {
        if key == Tk::ResumeWindow {
            f.c.on_timer(key);
            closed = true;
        }
    }
    closed
}

#[tokio::test(start_paused = true)]
async fn the_event_loop_switches_the_spotter_with_the_music() {
    let mut f = controller();
    f.music.set(PlayState::Playing);
    f.c.timers.set(Tk::TimerTick, 1);
    run_for(&mut f, Duration::from_millis(5)).await;
    let on = "frontend.commands true".to_owned();
    assert_eq!(f.calls().iter().filter(|c| **c == on).count(), 1);
    f.music.set(PlayState::Idle);
    f.c.timers.set(Tk::TimerTick, 1);
    run_for(&mut f, Duration::from_millis(5)).await;
    assert!(f.calls().contains(&"frontend.commands false".to_owned()));
}

#[tokio::test]
async fn a_volume_key_does_not_click_during_a_call() {
    for (in_call, clicks) in [(false, 1), (true, 0)] {
        let mut f = controller();
        f.c.call_active = in_call;
        let volume = f.c.st.volume;
        f.calls();
        f.c.set_volume(volume + 0.2, true);
        let played = f.calls();
        let played = played.iter().filter(|c| c.starts_with("player.play"));
        assert_eq!(played.count(), clicks, "in call: {in_call}");
    }
}

#[tokio::test(start_paused = true)]
async fn only_resume_is_accepted_while_the_music_is_paused() {
    let mut f = controller();
    assert!(!spotter(&mut f));
    play_then_pause(&mut f);
    assert!(spotter(&mut f));
    for word in [
        "дальше",
        "следующий",
        "назад",
        "громче",
        "тише",
        "пауза",
        "стоп",
        "хватит",
    ] {
        f.c.on_command(word);
        assert_eq!(f.calls(), Vec::<String>::new(), "{word}");
    }
    for word in ["продолжи", "играй"] {
        f.c.on_command(word);
        assert_eq!(f.calls(), ["sendspin.transport Play"], "{word}");
    }
    f.c.call_active = true;
    assert!(!spotter(&mut f));
}

#[tokio::test(start_paused = true)]
async fn the_spotter_switches_off_ten_minutes_after_the_pause() {
    let mut f = controller();
    play_then_pause(&mut f);
    assert!(!resume_window_closes_within(&mut f, 9 * 60).await);
    f.c.publish_media();
    let seq = f.c.session.start_announce();
    f.c.publish_media();
    f.c.play_done(Pending::MediaAnnounce { seq }, true);
    assert!(spotter(&mut f));
    assert!(resume_window_closes_within(&mut f, 61).await);
    assert!(!spotter(&mut f));
    f.c.publish_media();
    assert!(!spotter(&mut f), "an update does not reopen it");
    f.c.on_command("продолжи");
    assert_eq!(f.calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_second_pause_restarts_the_resume_window() {
    let mut f = controller();
    play_then_pause(&mut f);
    assert!(!resume_window_closes_within(&mut f, 9 * 60).await);
    play_then_pause(&mut f);
    assert!(!resume_window_closes_within(&mut f, 9 * 60).await);
    f.c.publish_media();
    assert!(spotter(&mut f));
    assert!(resume_window_closes_within(&mut f, super::RESUME_LISTEN_MS / 1000 + 1).await);
    assert!(!spotter(&mut f));
    play_then_pause(&mut f);
    assert!(spotter(&mut f));
}

#[tokio::test(start_paused = true)]
async fn playback_keeps_every_command_without_a_time_limit() {
    let mut f = controller();
    play_then_pause(&mut f);
    f.streaming.set(true);
    f.c.on_sendspin(pulsar_sendspin::SendspinEvent::Stream(true));
    f.c.settle_commands();
    assert!(!f.c.timers.is_set(Tk::ResumeWindow));
    assert!(!resume_window_closes_within(&mut f, 3600).await);
    f.c.publish_media();
    assert!(spotter(&mut f));
    f.c.on_command("дальше");
    assert!(f.calls().contains(&"sendspin.transport Next".to_owned()));
    f.c.on_command("громче");
    assert!(f.calls().iter().any(|c| c.starts_with("mixer.volume")));
}

#[tokio::test(start_paused = true)]
async fn a_paused_phone_has_the_same_resume_window() {
    let mut f = controller_with_bluetooth();
    let changed = || BtEvent::Changed {
        connection: Some(1),
    };
    {
        let mut st = f.bt.borrow_mut();
        st.enabled = true;
        st.connection = Some(1);
        st.admitted = true;
        st.starts = pulsar_core::audio_start_order();
        st.playback = Some(Playback::Playing);
    }
    f.c.on_bluetooth(changed());
    f.c.settle_commands();
    f.bt.borrow_mut().playback = Some(Playback::Paused);
    f.c.on_bluetooth(changed());
    assert!(spotter(&mut f));
    f.c.on_command("дальше");
    assert_eq!(f.calls(), Vec::<String>::new());
    f.c.on_command("продолжи");
    assert_eq!(f.calls(), ["bt.avr Play"]);
    assert!(resume_window_closes_within(&mut f, super::RESUME_LISTEN_MS / 1000 + 1).await);
    assert!(!spotter(&mut f));
    f.c.on_command("продолжи");
    assert_eq!(f.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn a_refused_previous_is_handed_to_home_assistant() {
    let handed = "fire_button VoicePrevious".to_owned();
    let mut f = controller();
    f.streaming.set(true);
    f.calls();
    f.c.on_command("назад");
    let calls = f.calls();
    assert!(
        calls.contains(&"sendspin.transport Previous".to_owned()),
        "{calls:?}"
    );
    assert!(!calls.contains(&handed), "{calls:?}");
    f.offers.set(false);
    f.c.on_command("назад");
    assert_eq!(f.calls(), ["sendspin.transport Previous"]);
    f.subscribed.set(true);
    f.c.on_command("назад");
    assert!(f.calls().contains(&handed));
    f.c.on_command("дальше");
    let calls = f.calls();
    assert!(
        !calls.iter().any(|c| c.starts_with("fire_button")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn local_endpoint_end_is_reported_through_the_frontend_path() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.local_endpointing = true;
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    f.calls();
    for _ in 0..6 {
        f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![10_000; 512]));
    }
    for _ in 0..44 {
        f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![0; 512]));
    }
    let calls = f.calls();
    assert!(calls.contains(&"ha.audio_end".to_owned()), "{calls:?}");
    assert_eq!(f.c.session.phase(), super::logic::Phase::Processing);
}

fn wake(phrase: &str, prior: Option<EndpointPrior>) -> RunStart<'_> {
    RunStart::Wake {
        phrase,
        preroll: &[],
        live: &[],
        prior,
    }
}

const WAKE_PRIOR: EndpointPrior = EndpointPrior {
    noise_db: -60.0,
    speech_db: -20.0,
};

fn hear(f: &mut Fixture, sample: i16, blocks: usize) {
    for _ in 0..blocks {
        f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![sample; 512]));
    }
}

fn audio_ended(f: &Fixture) -> bool {
    f.calls().contains(&"ha.audio_end".to_owned())
}

type ListeningEnd = (RunKind, EndedBy, Option<f64>);

thread_local! {
    static ENDS: RefCell<Vec<ListeningEnd>> = const { RefCell::new(Vec::new()) };
    static RESULTS: RefCell<Vec<PipelineResult>> = const { RefCell::new(Vec::new()) };
}

fn endpoint_controller(local: bool) -> Fixture {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.local_endpointing = local;
    f.c.listening_ended = |run, by, delay| ENDS.with_borrow_mut(|ends| ends.push((run, by, delay)));
    f.c.pipeline_finished = |result| RESULTS.with_borrow_mut(|results| results.push(result));
    f
}

#[tokio::test]
async fn a_follow_up_ends_on_the_level_of_the_last_wake_word() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    f.c.start_pipeline(&RunStart::Followup);
    f.calls();
    hear(&mut f, 3_000, 10);
    hear(&mut f, 0, 43);
    assert!(!audio_ended(&f));
    hear(&mut f, 0, 1);
    assert!(audio_ended(&f));
    assert_eq!(
        ENDS.take(),
        [(RunKind::Followup, EndedBy::Local, Some(1.408))]
    );
}

#[tokio::test]
async fn a_gain_change_forgets_the_wake_level() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    f.c.on_api(ApiEvent::Number(NumberId::MicGain, 20.0));
    f.c.start_pipeline(&RunStart::Button);
    let (_, gate) = f.c.session.listening().expect("listening");
    assert!(!gate.armed());
}

#[tokio::test]
async fn without_a_wake_level_the_station_ends_only_what_ha_heard() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&RunStart::Button);
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttStart]);
    f.calls();
    hear(&mut f, 0, 20);
    hear(&mut f, 3_000, 12);
    f.c.on_voice_event(VaEvent::SttVadStart, &HashMap::new());
    hear(&mut f, 3_000, 10);
    hear(&mut f, 0, 44);
    assert!(audio_ended(&f));
    assert_eq!(
        ENDS.take(),
        [(RunKind::Button, EndedBy::Local, Some(1.408))]
    );
}

#[tokio::test]
async fn with_local_endpointing_off_only_ha_ends_the_phrase() {
    let mut f = endpoint_controller(false);
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    assert!(!f.c.timers.is_set(Tk::ListenLimit));
    f.calls();
    hear(&mut f, 3_000, 10);
    hear(&mut f, 0, 200);
    assert!(!audio_ended(&f));
    assert!(f.c.session.is_listening());
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttVadEnd]);
    assert!(!f.c.session.is_listening());
    assert_eq!(ENDS.take(), [(RunKind::Wake, EndedBy::Ha, Some(6.4))]);
    f.c.start_pipeline(&RunStart::Conversation);
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttStart]);
    assert!(!f.c.timers.is_set(Tk::FollowupWait));
}

#[tokio::test(start_paused = true)]
async fn the_listening_limit_is_not_moved_by_events() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&wake("alice", None));
    let started = tokio::time::Instant::now();
    tokio::time::advance(Duration::from_secs(10)).await;
    events(
        &mut f,
        &[VaEvent::RunStart, VaEvent::SttStart, VaEvent::SttVadStart],
    );
    while f.c.timers.next().await != Tk::ListenLimit {}
    assert_eq!(started.elapsed().as_secs(), 15);
    f.calls();
    f.c.on_timer(Tk::ListenLimit);
    assert!(audio_ended(&f));
    assert_eq!(f.c.session.phase(), super::logic::Phase::Processing);
    assert_eq!(ENDS.take(), [(RunKind::Wake, EndedBy::Limit, None)]);
}

#[tokio::test]
async fn silence_after_start_conversation_closes_the_dialog() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&RunStart::Conversation);
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttStart]);
    assert!(f.c.timers.is_set(Tk::FollowupWait));
    f.c.on_timer(Tk::FollowupWait);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    assert!(!f.c.timers.is_set(Tk::ListenLimit));
    assert_eq!(
        ENDS.take(),
        [(RunKind::Conversation, EndedBy::NoSpeech, None)]
    );
    assert_eq!(RESULTS.take(), [PipelineResult::Cancelled]);
}

#[tokio::test]
async fn speech_heard_by_the_station_stops_the_silence_timer() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    f.c.start_pipeline(&RunStart::Conversation);
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttStart]);
    hear(&mut f, 3_000, 4);
    assert!(f.c.timers.is_set(Tk::FollowupWait));
    hear(&mut f, 3_000, 1);
    assert!(!f.c.timers.is_set(Tk::FollowupWait));
}

#[tokio::test]
async fn runs_without_an_answer_are_counted_as_cancelled() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&wake("alice", None));
    f.c.on_wake("alice", -12.0, vec![], None, None);
    assert_eq!(RESULTS.take(), [PipelineResult::Cancelled], "replaced");
    f.c.action_button();
    assert_eq!(RESULTS.take(), [PipelineResult::Cancelled], "button");
    assert_eq!(ENDS.take(), []);

    f.c.start_pipeline(&RunStart::Button);
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::Error, &va(&[("code", "stt-no-text-recognized")]));
    f.c.on_voice_event(VaEvent::RunEnd, &HashMap::new());
    assert_eq!(RESULTS.take(), [PipelineResult::Cancelled], "no speech");
    assert_eq!(ENDS.take(), [(RunKind::Button, EndedBy::Ha, None)]);

    f.c.start_pipeline(&RunStart::Button);
    f.c.voice_link_lost();
    assert_eq!(RESULTS.take(), [PipelineResult::Error], "link lost");
}

#[tokio::test]
async fn runs_that_ha_completes_are_counted_as_ok() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&RunStart::Button);
    events(&mut f, &HEARD_BY_HA);
    f.c.on_voice_event(VaEvent::RunEnd, &HashMap::new());
    assert_eq!(RESULTS.take(), [PipelineResult::Ok], "no spoken answer");

    f.c.start_pipeline(&RunStart::Button);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    f.c.on_wake("alice", -12.0, vec![], None, None);
    assert_eq!(RESULTS.take(), [PipelineResult::Ok], "answer interrupted");
}

#[tokio::test]
async fn an_error_before_run_start_ends_the_dialog_at_once() {
    let mut f = endpoint_controller(true);
    f.c.start_pipeline(&RunStart::Button);
    f.c.on_voice_event(VaEvent::Error, &va(&[("code", "pipeline-not-found")]));
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    assert!(!f.c.timers.is_set(Tk::Watchdog));
    assert!(f.c.timers.is_set(Tk::UiAfterError));
    assert_eq!(RESULTS.take(), [PipelineResult::Error]);

    f.c.start_pipeline(&RunStart::Button);
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.start_pipeline(&RunStart::Button);
    f.c.on_voice_event(VaEvent::Error, &va(&[("code", "stt-stream-failed")]));
    assert!(
        f.c.session.is_listening(),
        "the error is the replaced run's"
    );
}

#[tokio::test]
async fn run_start_while_speaking_lets_the_next_answer_play() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    let first = va(&[("url", "/a.mp3")]);
    f.c.on_voice_event(VaEvent::RunStart, &first);
    f.c.on_voice_event(VaEvent::TtsEnd, &first);
    assert!(f.c.session.is_speaking());
    assert!(f.c.session.tts_played());
    let second = va(&[("url", "/b.mp3")]);
    f.calls();
    f.c.on_voice_event(VaEvent::RunStart, &second);
    f.c.on_voice_event(VaEvent::TtsEnd, &second);
    let calls = f.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("/b.mp3")),
        "{calls:?}"
    );
    assert!(f.c.session.tts_played());
}

#[tokio::test]
async fn run_end_after_a_reset_run_start_closes_the_dialog() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    let data = va(&[("url", "/a.mp3")]);
    f.c.on_voice_event(VaEvent::RunStart, &data);
    f.c.on_voice_event(VaEvent::TtsEnd, &data);
    assert!(f.c.session.is_speaking());
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::RunEnd, &HashMap::new());
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
}

#[tokio::test]
async fn followup_continues_then_closes_its_window() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    let data = va(&[("url", "/a.mp3")]);
    f.c.on_voice_event(VaEvent::RunStart, &data);
    f.c.on_voice_event(VaEvent::SttVadStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::IntentEnd, &va(&[("continue_conversation", "1")]));
    f.c.on_voice_event(VaEvent::TtsStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::TtsEnd, &data);
    let dialog = f.c.session.current_id();
    f.calls();
    f.c.play_done(Pending::Tts { dialog }, true);
    assert!(
        f.c.session.is_listening(),
        "follow-up reopens the microphone"
    );
    assert!(f.c.session.followup_awaiting_speech());
    let calls = f.calls();
    assert!(
        calls.contains(&"ha.voice_start 2 ''".to_owned()),
        "{calls:?}"
    );
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::SttStart, &HashMap::new());
    assert!(f.c.timers.is_set(Tk::FollowupWait));
    f.c.on_timer(Tk::FollowupWait);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
}

#[tokio::test]
async fn stt_stop_word_cancels_a_button_dialog_but_not_a_wake_dialog() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.calls();
    f.c.on_voice_event(VaEvent::SttEnd, &va(&[("text", "стоп")]));
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(calls.contains(&"ha.voice_stop".to_owned()), "{calls:?}");
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("cancel")),
        "{calls:?}"
    );
    f.c.start_pipeline(&wake("alice", None));
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.calls();
    f.c.on_voice_event(VaEvent::SttEnd, &va(&[("text", "стоп")]));
    assert_eq!(f.c.session.phase(), super::logic::Phase::Processing);
    assert!(!f.calls().iter().any(|c| c == "ha.voice_stop"));
}

#[tokio::test]
async fn lost_arbitration_blocks_commands_until_the_window_ends() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.c.on_wake("alice", -20.0, vec![0; 2], None, None);
    let id = f.c.wake.claim_id().unwrap();
    f.calls();
    f.c.on_arbiter_decided(id, false, &claim("station-b", false, -10.0), 1);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    assert!(f.c.wake.blocked(pulsar_core::now_ms()));
    assert!(
        f.calls().contains(&"frontend.streaming false".to_owned()),
        "no dialog started"
    );
    f.c.cancel_arbitration();
    assert!(f.c.wake.blocked(pulsar_core::now_ms()));
    f.calls();
    f.c.on_command("громче");
    let calls = f.calls();
    assert!(
        !calls.iter().any(|c| c.starts_with("mixer.")),
        "blocked: {calls:?}"
    );
    f.c.on_wake("alice", -12.0, vec![0; 2], None, None);
    assert!(f.c.wake.is_claiming());
    assert!(!f.c.wake.blocked(pulsar_core::now_ms()));
}

#[tokio::test]
async fn repeated_wake_replaces_the_pending_claim() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.c.on_wake("alice", -20.0, vec![0; 2], None, Some("hit-1".into()));
    let first = f.c.wake.claim_id().unwrap();
    f.c.on_wake("alice", -10.0, vec![1; 2], None, Some("hit-2".into()));
    let second = f.c.wake.claim_id().unwrap();
    assert_ne!(first, second);
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.outcome hit-1 Cancelled None".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"arbiter.cancel".to_owned()), "{calls:?}");
}

#[tokio::test]
async fn watchdog_bounds_listening_and_processing() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    assert_eq!(f.c.session.watchdog_ms(), Some(30_000));
    assert!(f.c.timers.is_set(Tk::Watchdog));
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::SttVadEnd, &HashMap::new());
    assert_eq!(f.c.session.watchdog_ms(), Some(120_000));
    f.calls();
    f.c.on_timer(Tk::Watchdog);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(calls.contains(&"ha.voice_stop".to_owned()), "{calls:?}");
    assert!(calls.contains(&"leds.ui Error".to_owned()), "{calls:?}");
}

#[tokio::test]
async fn announce_ducks_music_and_leaves_a_dialog_listening() {
    let mut f = controller();
    f.music.set(PlayState::Playing);
    f.streaming.set(true);
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    f.calls();
    f.c.on_announce(AnnounceRequest {
        media_id: "/a.mp3".into(),
        text: "hello".into(),
        preannounce_media_id: String::new(),
        start_conversation: false,
    });
    let calls = f.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("/a.mp3")),
        "{calls:?}"
    );
    assert_eq!(
        f.c.session.phase(),
        super::logic::Phase::Listening,
        "the dialog is not taken over"
    );
    let seq = f.c.session.announce_id().unwrap();
    f.calls();
    f.c.play_done(Pending::Announce { conv: false, seq }, true);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Listening);
    let calls = f.calls();
    assert!(
        calls.contains(&"ha.announce_finished true".to_owned()),
        "{calls:?}"
    );
    assert!(!f.c.session.announcing());
}

#[tokio::test]
async fn wake_during_the_timer_ring_takes_the_turn_without_a_dialog() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.c.on_api(ApiEvent::Timer(TimerInfo {
        event: TimerEvent::Finished,
        id: "a".into(),
        name: "tea".into(),
        total_seconds: 10,
        seconds_left: 0,
        is_active: false,
    }));
    assert!(f.c.timers_ha.ringing());
    f.calls();
    f.c.on_wake("alice", -15.0, vec![0; 2], None, None);
    assert!(!f.c.timers_ha.ringing());
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(
        calls.contains(&"arbiter.claim 'ricardo' -15 busy=true decide=false".to_owned()),
        "{calls:?}"
    );
    assert!(
        !calls.iter().any(|c| c.starts_with("ha.voice_start")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn wake_recording_reports_cancelled_and_answered_hits() {
    let mut f = controller();
    f.c.on_wake("alice", -12.0, vec![], None, Some("hit-1".into()));
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.outcome hit-1 Cancelled None".to_owned()),
        "{calls:?}"
    );
    f.subscribed.set(true);
    f.c.on_wake("alice", -12.0, vec![], None, Some("hit-2".into()));
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.c.on_voice_event(VaEvent::SttEnd, &va(&[("text", "выключи свет")]));
    f.c.finish_interaction();
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.outcome hit-2 Answered Some(\"выключи свет\")".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn mute_during_the_dialog_cancels_the_recorded_hit() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.on_wake("alice", -12.0, vec![], None, Some("hit-1".into()));
    assert!(f.c.session.is_listening());
    f.calls();
    f.c.on_api(ApiEvent::Switch(SwitchId::Microphones, false));
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.outcome hit-1 Cancelled None".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"ha.voice_stop".to_owned()), "{calls:?}");
}

#[tokio::test]
async fn ha_disconnect_mid_dialog_ends_it_and_stops_the_run() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&RunStart::Followup);
    f.c.on_voice_event(VaEvent::RunStart, &HashMap::new());
    f.calls();
    f.c.on_voice_subscribed(false);
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    let calls = f.calls();
    assert!(!calls.contains(&"ha.voice_stop".to_owned()), "{calls:?}");
    assert!(
        calls.contains(&"frontend.streaming false".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn dry_run_switch_reaches_the_frontend() {
    let mut f = controller();
    f.calls();
    f.c.on_api(ApiEvent::Switch(SwitchId::WakeDryRun, true));
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.wake_dry_run true".to_owned()),
        "{calls:?}"
    );
    assert!(f.c.st.wake_dry_run);
}

#[tokio::test]
async fn an_incoming_call_quiets_the_station_and_the_end_restores_it() {
    let mut f = controller();
    f.music.set(PlayState::Playing);
    f.streaming.set(true);
    f.calls();
    f.c.on_call_event(Some(pulsar_call::CallEvent::Incoming {
        caller: "phone".into(),
    }));
    assert!(f.c.in_call());
    let calls = f.calls();
    assert!(
        calls.contains(&"player.pause Music".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"sendspin.transport Pause".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.detection false".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.streaming true".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"leds.ui Call".to_owned()), "{calls:?}");
    assert!(calls.contains(&"clock.ui Call".to_owned()), "{calls:?}");
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("player.play Announce") && c.contains("timer")),
        "{calls:?}"
    );
    f.c.on_call_event(Some(pulsar_call::CallEvent::Active));
    assert!(
        f.calls().contains(&"player.stop Announce".to_owned()),
        "сигнал вызова не остановлен"
    );
    f.music.set(PlayState::Paused);

    f.c.on_call_event(Some(pulsar_call::CallEvent::Ended));
    assert!(!f.c.in_call());
    let calls = f.calls();
    assert!(
        calls.contains(&"frontend.streaming false".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"frontend.detection true".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"player.resume Music".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&"leds.ui Idle".to_owned()), "{calls:?}");
}

fn incoming_call(f: &mut Fixture) {
    f.c.on_call_event(Some(pulsar_call::CallEvent::Incoming {
        caller: "phone".into(),
    }));
}

fn streaming_changes(calls: &[String]) -> Vec<&str> {
    calls
        .iter()
        .filter_map(|c| c.strip_prefix("frontend.streaming "))
        .collect()
}

#[tokio::test]
async fn a_call_ends_the_dialog_and_keeps_its_microphone() {
    for speaking in [false, true] {
        let mut f = controller();
        f.subscribed.set(true);
        f.c.on_wake("ricardo", -12.0, vec![0; 2], None, Some("hit-1".into()));
        f.c.on_voice_event(VaEvent::RunStart, &va(&[("url", "/a.mp3")]));
        if speaking {
            f.c.on_voice_event(VaEvent::TtsEnd, &va(&[("url", "/a.mp3")]));
            assert!(f.c.session.is_speaking());
        }
        f.calls();
        incoming_call(&mut f);
        assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
        let calls = f.calls();
        assert!(calls.contains(&"ha.voice_stop".to_owned()), "{calls:?}");
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("frontend.outcome hit-1 Cancelled")),
            "{calls:?}"
        );
        assert!(!streaming_changes(&calls).contains(&"false"), "{calls:?}");
        assert!(f.c.streaming);

        f.c.on_voice_event(VaEvent::TtsEnd, &va(&[("url", "/late.mp3")]));
        f.c.on_voice_event(VaEvent::RunEnd, &HashMap::new());
        let calls = f.calls();
        assert!(!calls.iter().any(|c| c.contains("late.mp3")), "{calls:?}");
        assert!(f.c.streaming);
        f.c.on_call_event(Some(pulsar_call::CallEvent::Ended));
        assert!(!f.c.streaming);
    }
}

#[tokio::test]
async fn a_call_cancels_the_claim_and_keeps_its_microphone() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.c.on_wake("ricardo", -12.0, vec![0; 2], None, None);
    let id = f.c.wake.claim_id().unwrap();
    f.calls();
    incoming_call(&mut f);
    assert!(!f.c.wake.is_claiming());
    f.c.on_arbiter_decided(id, true, &claim("station-a", false, -12.0), 0);
    let calls = f.calls();
    assert!(calls.contains(&"arbiter.cancel".to_owned()), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("ha.voice_start")),
        "{calls:?}"
    );
    assert!(streaming_changes(&calls).is_empty(), "{calls:?}");
    assert!(f.c.streaming);
}

#[tokio::test]
async fn a_timer_ring_waits_for_the_end_of_the_call() {
    let mut f = controller();
    let rings = |calls: &[String]| {
        calls
            .iter()
            .filter(|c| c.starts_with("player.play Announce"))
            .count()
    };
    let finished = TimerInfo {
        event: TimerEvent::Finished,
        id: "t".into(),
        name: "tea".into(),
        total_seconds: 1,
        seconds_left: 0,
        is_active: false,
    };
    f.c.on_timer_event(finished.clone());
    f.calls();
    incoming_call(&mut f);
    let calls = f.calls();
    assert_eq!(rings(&calls), 1, "only the call cue: {calls:?}");
    assert!(calls.contains(&"leds.ui Call".to_owned()), "{calls:?}");
    f.c.play_done(Pending::Ring, false);
    f.c.on_timer(Tk::RingTick);
    f.c.on_timer_event(finished);
    let calls = f.calls();
    assert_eq!(rings(&calls), 0, "{calls:?}");
    f.c.on_call_event(Some(pulsar_call::CallEvent::Ended));
    let calls = f.calls();
    assert_eq!(rings(&calls), 1, "{calls:?}");
    assert!(calls.contains(&"leds.ui TimerRing".to_owned()), "{calls:?}");
}

#[tokio::test]
async fn an_announcement_during_a_call_starts_no_conversation() {
    let mut f = controller();
    f.subscribed.set(true);
    incoming_call(&mut f);
    let seq = f.c.session.start_announce();
    f.calls();
    f.c.play_done(Pending::Announce { conv: true, seq }, true);
    let calls = f.calls();
    assert!(
        !calls.iter().any(|c| c.starts_with("ha.voice_start")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn unmuting_during_a_call_leaves_the_spotter_off() {
    let mut f = controller();
    incoming_call(&mut f);
    f.c.on_input(pulsar_hw::InputEvent::Mute(true));
    f.calls();
    f.c.on_input(pulsar_hw::InputEvent::Mute(false));
    let calls = f.calls();
    assert!(
        !calls.contains(&"frontend.detection true".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn the_music_returns_to_full_volume_after_a_call() {
    let mut f = controller();
    f.streaming.set(true);
    let full = f.c.media.music_gain(f.c.st.volume, false).to_string();
    incoming_call(&mut f);
    f.c.on_api(ApiEvent::Announce(AnnounceRequest {
        media_id: "/a.mp3".into(),
        text: "a".into(),
        preannounce_media_id: String::new(),
        start_conversation: false,
    }));
    let seq = f.c.session.announce_id().unwrap();
    f.c.play_done(Pending::Announce { conv: false, seq }, true);
    f.calls();
    f.c.on_call_event(Some(pulsar_call::CallEvent::Ended));
    assert_eq!(music_gains(&f.calls()), [full.as_str()]);
}

#[tokio::test]
async fn the_end_of_a_call_resumes_the_phone_and_not_the_sendspin_queue() {
    let mut f = controller_with_bluetooth();
    f.connected.set(true);
    {
        let mut st = f.bt.borrow_mut();
        st.enabled = true;
        st.connection = Some(1);
        st.admitted = true;
        st.playback = Some(Playback::Playing);
    }
    incoming_call(&mut f);
    f.bt.borrow_mut().playback = Some(Playback::Paused);
    let calls = f.calls();
    assert!(calls.contains(&"bt.avr Pause".to_owned()), "{calls:?}");
    f.c.on_call_event(Some(pulsar_call::CallEvent::Ended));
    let calls = f.calls();
    assert!(calls.contains(&"bt.avr Play".to_owned()), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("sendspin.transport")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_second_wake_while_listening_keeps_the_words_said_during_the_claim() {
    let mut f = controller();
    with_arbitration(&mut f);
    f.c.on_wake("ricardo", -12.0, vec![0; 4], None, None);
    let first = f.c.wake.claim_id().unwrap();
    f.c.on_arbiter_decided(first, true, &claim("station-a", false, -12.0), 0);
    assert!(f.c.session.is_listening());
    f.c.on_wake("ricardo", -12.0, vec![0; 5], None, None);
    f.calls();
    f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![9; 7]));
    let second = f.c.wake.claim_id().unwrap();
    f.c.on_arbiter_decided(second, true, &claim("station-a", false, -12.0), 0);
    let calls = f.calls();
    let start = calls
        .iter()
        .position(|c| c.starts_with("ha.voice_start 2"))
        .unwrap();
    let sent: Vec<_> = calls[start..]
        .iter()
        .filter(|c| c.starts_with("ha.audio "))
        .collect();
    assert_eq!(sent, ["ha.audio 5", "ha.audio 7"]);
    assert!(streaming_changes(&calls).is_empty(), "{calls:?}");
}

#[tokio::test]
async fn the_action_button_hangs_up_a_call() {
    let mut f = controller();
    f.c.on_call_event(Some(pulsar_call::CallEvent::Incoming {
        caller: "phone".into(),
    }));
    f.call_phase.set(pulsar_call::CallPhase::Active);
    f.calls();
    f.c.on_input(pulsar_hw::InputEvent::Button(
        pulsar_hw::Button::Action,
        pulsar_hw::Press::Short,
    ));
    let calls = f.calls();
    assert!(calls.contains(&"call.hangup".to_owned()), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("ha.event")),
        "{calls:?}"
    );
}

#[tokio::test]
async fn muting_the_microphone_during_a_call_only_silences_the_uplink() {
    let mut f = controller();
    f.c.on_call_event(Some(pulsar_call::CallEvent::Incoming {
        caller: "phone".into(),
    }));
    f.call_phase.set(pulsar_call::CallPhase::Active);
    f.calls();
    f.c.on_input(pulsar_hw::InputEvent::Mute(true));
    let calls = f.calls();
    assert!(
        calls.contains(&"call.set_muted true".to_owned()),
        "{calls:?}"
    );
    assert!(f.call_muted.get(), "uplink mute must reach the call handle");
    assert!(f.c.in_call());
    assert!(!calls.iter().any(|c| c == "call.hangup"), "{calls:?}");
}

#[tokio::test]
async fn clean_vqe_audio_goes_to_the_uplink_during_a_call() {
    let mut f = controller();
    f.c.on_call_event(Some(pulsar_call::CallEvent::Incoming {
        caller: "phone".into(),
    }));
    f.calls();
    f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![1; 512]));
    let calls = f.calls();
    assert!(calls.contains(&"call.uplink 512".to_owned()), "{calls:?}");
    assert!(!calls.contains(&"ha.audio".to_owned()), "{calls:?}");
}

#[test]
fn answer_latency_is_once_per_wake_run_and_excludes_playback() {
    let mut wake = RunMetric {
        started_ms: 1_000,
        wake: true,
        answer_started: false,
        stages: None,
    };
    assert_eq!(wake.answer_latency(3_500), Some(2.5));
    assert_eq!(wake.answer_latency(20_000), None);
    let mut button = RunMetric {
        started_ms: 1_000,
        wake: false,
        answer_started: false,
        stages: None,
    };
    assert_eq!(button.answer_latency(1_500), None);
}

#[tokio::test]
async fn wake_to_answer_is_sampled_at_tts_start() {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.start_pipeline(&wake("Рикардо", None));
    let started = f.c.run_metric.expect("pipeline run").started_ms;
    let mut data = HashMap::new();
    data.insert("url".to_owned(), "/a.mp3".to_owned());
    f.c.on_voice_event(VaEvent::RunStart, &data);
    f.c.on_voice_event(VaEvent::TtsStart, &data);
    assert!(
        !f.c.run_metric.expect("pipeline run").answer_started,
        "TTS_START alone does not start playback"
    );
    f.c.on_voice_event(VaEvent::TtsEnd, &data);
    let run = f.c.run_metric.expect("pipeline run");
    assert!(
        run.answer_started,
        "sample is taken when TTS playback starts"
    );
    assert_eq!(run.started_ms, started);
}

thread_local! {
    static STAGES: RefCell<Vec<pulsar_metrics::AssistantStage>> = const { RefCell::new(Vec::new()) };
}

fn recorded_stages() -> Vec<pulsar_metrics::AssistantStage> {
    STAGES.take()
}

fn staged_controller() -> Fixture {
    let mut f = controller();
    f.subscribed.set(true);
    f.c.observe_stage = |stage, _| STAGES.with_borrow_mut(|stages| stages.push(stage));
    f
}

fn events(f: &mut Fixture, list: &[VaEvent]) {
    for ev in list {
        f.c.on_voice_event(*ev, &va(&[("url", "/a.mp3")]));
    }
}

fn answer_id(f: &Fixture) -> PlayId {
    *f.c.pending
        .iter()
        .find(|(_, p)| matches!(p, Pending::Tts { .. }))
        .expect("answer playback")
        .0
}

fn play_answer(f: &mut Fixture, ok: bool) {
    let id = answer_id(f);
    f.c.on_player(pulsar_media::PlayerEvent::AnnounceStarted { id });
    f.c.on_player(pulsar_media::PlayerEvent::Done { id, ok });
}

const HEARD_BY_HA: [VaEvent; 7] = [
    VaEvent::RunStart,
    VaEvent::SttStart,
    VaEvent::SttVadStart,
    VaEvent::SttVadEnd,
    VaEvent::SttEnd,
    VaEvent::IntentStart,
    VaEvent::IntentEnd,
];
const ANSWERED: [VaEvent; 3] = [VaEvent::TtsStart, VaEvent::TtsEnd, VaEvent::RunEnd];

#[tokio::test]
async fn stages_are_recorded_when_the_answer_has_played() {
    use pulsar_metrics::AssistantStage::{Intent, Stt, Tts};
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    assert_eq!(recorded_stages(), []);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
}

#[tokio::test]
async fn stages_count_a_phrase_ended_by_the_station() {
    use pulsar_metrics::AssistantStage::{Intent, Stt, Tts};
    let mut f = staged_controller();
    f.c.local_endpointing = true;
    f.c.start_pipeline(&wake("alice", Some(WAKE_PRIOR)));
    events(&mut f, &[VaEvent::RunStart, VaEvent::SttStart]);
    for level in [10_000; 6].into_iter().chain([0; 44]) {
        f.c.on_frontend(pulsar_audio::FrontendEvent::Audio(vec![level; 512]));
    }
    assert!(f.calls().contains(&"ha.audio_end".to_owned()));
    events(
        &mut f,
        &[VaEvent::SttEnd, VaEvent::IntentStart, VaEvent::IntentEnd],
    );
    events(&mut f, &ANSWERED);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
}

#[tokio::test]
async fn stages_skip_stt_when_the_recognizer_ends_the_phrase() {
    use pulsar_metrics::AssistantStage::{Intent, Tts};
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(
        &mut f,
        &[
            VaEvent::RunStart,
            VaEvent::SttStart,
            VaEvent::SttVadEnd,
            VaEvent::SttEnd,
            VaEvent::IntentStart,
            VaEvent::IntentEnd,
        ],
    );
    events(&mut f, &ANSWERED);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Intent, Tts]);
}

#[tokio::test]
async fn stages_without_an_answer_keep_only_stt() {
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &[VaEvent::RunEnd]);
    assert_eq!(recorded_stages(), [pulsar_metrics::AssistantStage::Stt]);
}

#[tokio::test]
async fn stages_of_failed_runs_are_dropped() {
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    f.c.on_voice_event(VaEvent::Error, &va(&[("code", "tts-failed")]));
    events(&mut f, &[VaEvent::RunEnd]);
    assert_eq!(recorded_stages(), []);

    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    f.c.on_timer(Tk::Watchdog);
    assert_eq!(recorded_stages(), []);

    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    play_answer(&mut f, false);
    assert_eq!(recorded_stages(), []);
}

#[tokio::test]
async fn stages_of_cancelled_runs_are_dropped() {
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    f.c.action_button();
    assert_eq!(f.c.session.phase(), super::logic::Phase::Idle);
    assert_eq!(recorded_stages(), []);

    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    f.c.action_button();
    assert_eq!(recorded_stages(), []);
}

#[tokio::test]
async fn stages_of_a_replaced_run_do_not_leak_into_the_next_one() {
    use pulsar_metrics::AssistantStage::{Intent, Stt, Tts};
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    let replaced = answer_id(&f);
    f.c.on_wake("alice", -12.0, vec![7; 4], None, None);
    f.c.on_player(pulsar_media::PlayerEvent::AnnounceStarted { id: replaced });
    f.c.on_player(pulsar_media::PlayerEvent::Done {
        id: replaced,
        ok: false,
    });
    assert_eq!(recorded_stages(), []);
    let fresh = f.c.run_metric.expect("new run").stages;
    assert_eq!(fresh, Some(super::stages::StageClock::default()));
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
}

#[tokio::test]
async fn stages_of_a_streamed_answer_end_the_intent_at_its_first_words() {
    use pulsar_metrics::AssistantStage::{Intent, Stt, Tts};
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA[..6]);
    f.c.on_voice_event(
        VaEvent::IntentProgress,
        &va(&[("tts_start_streaming", "1")]),
    );
    let id = answer_id(&f);
    f.c.on_player(pulsar_media::PlayerEvent::AnnounceStarted { id });
    let streamed = f.c.run_metric.expect("run").stages;
    std::thread::sleep(Duration::from_millis(5));
    events(&mut f, &ANSWERED[..2]);
    assert_eq!(f.c.run_metric.expect("run").stages, streamed);
    events(&mut f, &[VaEvent::IntentEnd, VaEvent::RunEnd]);
    f.c.on_player(pulsar_media::PlayerEvent::Done { id, ok: true });
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
}

#[tokio::test]
async fn stages_are_recorded_for_every_turn_of_a_conversation() {
    use pulsar_metrics::AssistantStage::{Intent, Stt, Tts};
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA[..6]);
    f.c.on_voice_event(VaEvent::IntentEnd, &va(&[("continue_conversation", "1")]));
    events(&mut f, &ANSWERED);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
    assert!(f.c.session.is_listening());
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    play_answer(&mut f, true);
    assert_eq!(recorded_stages(), [Stt, Intent, Tts]);
}

#[tokio::test]
async fn an_earcon_start_is_not_the_answer_start() {
    let mut f = staged_controller();
    f.c.start_pipeline(&RunStart::Followup);
    events(&mut f, &HEARD_BY_HA);
    events(&mut f, &ANSWERED);
    let before = f.c.run_metric.expect("run").stages;
    f.c.on_player(pulsar_media::PlayerEvent::AnnounceStarted { id: PlayId(999) });
    assert_eq!(f.c.run_metric.expect("run").stages, before);
}

#[tokio::test]
async fn bluetooth_switch_is_persisted_at_once_and_the_state_comes_from_the_service() {
    let mut f = controller_with_bluetooth();
    f.calls();
    f.c.on_api(ApiEvent::Switch(SwitchId::Bluetooth, true));
    let calls = f.calls();
    assert!(calls.contains(&"bt.enabled true".to_owned()), "{calls:?}");
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("publish_switch Bluetooth")),
        "{calls:?}"
    );
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(text.contains("\nbluetooth_enabled=1\n"), "{text}");

    f.bt.borrow_mut().status = "discoverable".into();
    f.bt.borrow_mut().pairing = true;
    f.c.on_bluetooth(BtEvent::Changed { connection: None });
    let calls = f.calls();
    assert!(
        calls.contains(&"publish_switch Bluetooth true".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"publish_text_sensor Bluetooth 'discoverable'".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"leds.bt_pairing true".to_owned()),
        "{calls:?}"
    );

    f.c.on_api(ApiEvent::Bluetooth {
        action: "off".into(),
    });
    assert!(f.calls().contains(&"bt.enabled false".to_owned()));
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(text.contains("\nbluetooth_enabled=0\n"), "{text}");
}

#[tokio::test]
async fn bluetooth_action_sends_avrcp_and_rejects_unknown_actions() {
    let mut f = controller_with_bluetooth();
    f.calls();
    f.c.on_api(ApiEvent::Bluetooth {
        action: "next".into(),
    });
    f.c.on_api(ApiEvent::Bluetooth {
        action: "prev".into(),
    });
    f.c.on_api(ApiEvent::Bluetooth {
        action: "reboot".into(),
    });
    let calls = f.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("bt."))
            .collect::<Vec<_>>(),
        ["bt.avr Next", "bt.avr Previous"]
    );
}

#[tokio::test]
async fn four_mute_presses_enable_bluetooth_and_without_the_service_nothing_happens() {
    let mut f = controller_with_bluetooth();
    f.calls();
    f.c.on_input(pulsar_hw::InputEvent::BluetoothPairing);
    assert!(f.calls().contains(&"bt.enabled true".to_owned()));
    assert!(f.c.st.bluetooth_enabled);

    let mut f = controller();
    f.calls();
    f.c.on_input(pulsar_hw::InputEvent::BluetoothPairing);
    f.c.on_api(ApiEvent::Switch(SwitchId::Bluetooth, true));
    assert!(!f.c.st.bluetooth_enabled);
    assert!(!f.calls().iter().any(|c| c.starts_with("bt.")));
}

#[tokio::test]
async fn bluetooth_connection_shows_ring_clock_and_takes_audio_by_start_order() {
    let mut f = controller_with_bluetooth();
    f.calls();
    {
        let mut st = f.bt.borrow_mut();
        st.enabled = true;
        st.connection = Some(1);
        st.status = "connected: Phone".into();
    }
    f.c.on_bluetooth(BtEvent::Changed {
        connection: Some(1),
    });
    let calls = f.calls();
    assert!(calls.contains(&"leds.bt_link true".to_owned()), "{calls:?}");
    assert!(
        calls.contains(&"clock.play BluetoothConnected".to_owned()),
        "{calls:?}"
    );

    let phone = pulsar_core::audio_start_order();
    {
        let mut st = f.bt.borrow_mut();
        st.admitted = true;
        st.starts = phone;
        st.playback = Some(Playback::Playing);
    }
    f.c.on_bluetooth(BtEvent::Changed {
        connection: Some(1),
    });
    let calls = f.calls();
    assert!(
        calls.contains(&format!("player.stop_music_before {phone}")),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"sendspin.pause_for_bluetooth".to_owned()),
        "{calls:?}"
    );
    assert!(calls.contains(&format!("bt.admit {phone}")), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("clock.play")),
        "{calls:?}"
    );

    let music = pulsar_core::audio_start_order();
    f.c.on_player(pulsar_media::PlayerEvent::MusicStarted {
        id: PlayId(7),
        order: music,
    });
    let calls = f.calls();
    assert!(
        calls.contains(&format!("bt.preempt_before {music}")),
        "{calls:?}"
    );

    f.c.on_bluetooth(BtEvent::Changed {
        connection: Some(1),
    });
    assert!(!f.calls().iter().any(|c| c.starts_with("bt.admit")));

    f.c.on_sendspin(pulsar_sendspin::SendspinEvent::Stream(true));
    let calls = f.calls();
    assert!(
        calls.iter().any(|c| c.starts_with("bt.preempt_before ")),
        "{calls:?}"
    );

    f.bt.borrow_mut().connection = None;
    f.c.on_bluetooth(BtEvent::Changed { connection: None });
    let calls = f.calls();
    assert!(
        calls.contains(&"leds.bt_link false".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"clock.play BluetoothDisconnected".to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn bluetooth_follows_the_music_gain_so_mute_and_ducking_reach_the_phone() {
    let mut f = controller_with_bluetooth();
    f.calls();
    f.c.set_muted(true);
    assert!(f.calls().contains(&"bt.gain 0".to_owned()));
    f.c.set_muted(false);
    let unducked = f.c.media.music_gain(f.c.st.volume, false);
    assert!(f.calls().contains(&format!("bt.gain {unducked}")));
    f.c.on_api(ApiEvent::Announce(AnnounceRequest {
        media_id: "http://192.0.2.10/a.mp3".into(),
        text: String::new(),
        preannounce_media_id: String::new(),
        start_conversation: false,
    }));
    let ducked = f.c.media.music_gain(f.c.st.volume, false);
    assert!(ducked < unducked);
    let calls = f.calls();
    assert!(calls.contains(&format!("bt.gain {ducked}")), "{calls:?}");
}

#[tokio::test]
async fn spotter_pause_goes_to_the_phone_that_started_last() {
    let mut f = controller_with_bluetooth();
    let phone = pulsar_core::audio_start_order();
    {
        let mut st = f.bt.borrow_mut();
        st.enabled = true;
        st.connection = Some(1);
        st.admitted = true;
        st.starts = phone;
        st.playback = Some(Playback::Playing);
    }
    f.c.on_bluetooth(BtEvent::Changed {
        connection: Some(1),
    });
    f.calls();
    f.c.on_command("пауза");
    let calls = f.calls();
    assert!(calls.contains(&"bt.avr Pause".to_owned()), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("sendspin.transport")),
        "{calls:?}"
    );
}

#[test]
fn local_endpointing_env_overrides_the_state_file() {
    assert!(local_endpointing_choice(None, true));
    assert!(!local_endpointing_choice(None, false));
    assert!(local_endpointing_choice(Some("1"), false));
    assert!(!local_endpointing_choice(Some("0"), true));
    assert!(local_endpointing_choice(Some(""), true));
    assert!(!local_endpointing_choice(Some("yes"), false));
}

#[test]
fn motion_allow_env_overrides_the_state_file_and_defaults_to_loopback() {
    use pulsar_motion::Access;
    let peer = "192.0.2.27".parse().unwrap();
    assert_eq!(motion_access_choice(None, ""), Access::LoopbackOnly);
    assert_eq!(motion_access_choice(Some("  "), ""), Access::LoopbackOnly);
    assert!(motion_access_choice(None, "192.0.2.27").permits(peer));
    assert!(!motion_access_choice(Some("192.0.2.28"), "192.0.2.27").permits(peer));
    assert!(motion_access_choice(Some(""), "192.0.2.27").permits(peer));
}

#[tokio::test]
async fn the_motion_allow_entity_updates_the_live_list_and_the_state_file() {
    let mut f = controller();
    let peer = "192.0.2.27".parse().unwrap();
    assert!(!f.c.motion_access.permits(peer));
    f.calls();
    f.c.on_api(ApiEvent::Text(
        TextId::MotionAllow,
        " 192.0.2.27 ,junk".into(),
    ));
    assert!(f.c.motion_access.permits(peer));
    assert_eq!(f.c.st.motion_allow, "192.0.2.27");
    let calls = f.calls();
    assert!(
        calls
            .iter()
            .any(|c| c == "publish_text MotionAllow '192.0.2.27'"),
        "{calls:?}"
    );
    assert!(
        !calls.iter().any(|c| c.starts_with("clock.text")),
        "{calls:?}"
    );
    f.c.flush_settings();
    let text = std::fs::read_to_string(f.path()).unwrap();
    assert!(
        text.ends_with("\nmotion_allow=192.0.2.27\nthinking_sound=Off\n"),
        "{text}"
    );
    f.c.on_api(ApiEvent::Text(TextId::MotionAllow, String::new()));
    assert!(!f.c.motion_access.permits(peer));
}
