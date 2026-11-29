use std::time::Duration;

use tokio::sync::mpsc::error::TryRecvError;

use super::*;

const UP: u16 = KEY_VOLUMEUP;
const KEY_MUTE: u16 = 113;
const KEY_ACTION: u16 = 582;

fn ev(type_: u16, code: u16, value: i32) -> RawInputEvent {
    RawInputEvent {
        type_,
        code,
        value,
        ..EMPTY_EVENT
    }
}

fn timed(mut event: RawInputEvent, ms: u32) -> RawInputEvent {
    event.sec = (ms / 1000) as _;
    event.usec = ((ms % 1000) * 1000) as _;
    event
}

fn key(code: u16, value: i32) -> [RawInputEvent; 2] {
    [ev(EV_KEY, code, value), ev(EV_SYN, SYN_REPORT, 0)]
}

struct Rig {
    m: Machine,
    rx: UnboundedReceiver<InputEvent>,
    keys: io::Result<KeyBits>,
    sw: io::Result<SwBits>,
}

impl Rig {
    fn new() -> Self {
        Self::with_keys(KEY_ACTION, 0)
    }

    fn with_keys(action_key: u16, mute_key: u16) -> Self {
        let (tx, rx) = unbounded_channel();
        let opt = |code: u16| (code != 0).then_some(code);
        Self {
            m: Machine::new(
                Rc::new(Cell::new(false)),
                tx,
                opt(action_key),
                opt(mute_key),
            ),
            rx,
            keys: Ok([0; 96]),
            sw: Ok([0; 8]),
        }
    }

    fn feed(&mut self, dev: Dev, events: &[RawInputEvent]) {
        let keys = self
            .keys
            .as_ref()
            .map_err(|e| io::Error::from(e.kind()))
            .copied();
        let sw = self
            .sw
            .as_ref()
            .map_err(|e| io::Error::from(e.kind()))
            .copied();
        let mut keys = Some(keys);
        let mut sw = Some(sw);
        self.m.process(
            dev,
            7,
            events,
            &mut || keys.take().expect("one key query"),
            &mut || sw.take().expect("one switch query"),
        );
    }

    async fn run(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            tokio::select! {
                biased;
                t = self.m.timers.next() => self.m.on_tick(t, |_| {}),
                () = tokio::time::sleep_until(end) => return,
            }
        }
    }

    async fn tick_with(&mut self, queued: &[RawInputEvent]) {
        let t = self.m.timers.next().await;
        self.m.on_tick(t, |m| {
            m.process(
                Dev::Keys,
                7,
                queued,
                &mut || Ok([0; 96]),
                &mut || Ok([0; 8]),
            );
        });
    }

    fn events(&mut self) -> Vec<InputEvent> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(e) => out.push(e),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return out,
            }
        }
    }
}

const SHORT: InputEvent = InputEvent::Button(Button::Action, Press::Short);
const LONG: InputEvent = InputEvent::Button(Button::Action, Press::Long);
const VOL_UP: InputEvent = InputEvent::Button(Button::VolumeUp, Press::Short);

#[tokio::test(start_paused = true)]
async fn mute_key_toggles_once_per_press() {
    let mut r = Rig::with_keys(KEY_ACTION, KEY_MUTE);
    r.feed(Dev::Keys, &key(KEY_MUTE, 1));
    assert_eq!(r.events(), [InputEvent::MuteToggle]);
    r.feed(Dev::Keys, &key(KEY_MUTE, 2));
    r.feed(Dev::Keys, &key(KEY_MUTE, 0));
    assert_eq!(r.events(), []);
    r.feed(Dev::Keys, &key(KEY_MUTE, 1));
    assert_eq!(r.events(), [InputEvent::MuteToggle]);

    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_MUTE, 1));
    r.feed(Dev::Keys, &key(KEY_MUTE, 0));
    assert_eq!(r.events(), []);
}

#[tokio::test(start_paused = true)]
async fn no_action_key_leaves_key_voicecommand_unhandled() {
    let mut r = Rig::with_keys(0, KEY_MUTE);
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(1000).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), []);
    r.feed(Dev::Keys, &key(KEY_MUTE, 1));
    assert_eq!(r.events(), [InputEvent::MuteToggle]);
}

#[tokio::test(start_paused = true)]
async fn action_long_fires_while_held_and_the_release_adds_nothing() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(799).await;
    assert_eq!(r.events(), []);
    r.run(1).await;
    assert_eq!(r.events(), [LONG]);
    r.run(2000).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), []);
}

#[tokio::test(start_paused = true)]
async fn action_short_needs_56_ms_and_300_ms_gap() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(55).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), []);
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(56).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), [SHORT]);
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(299).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), []);
    r.run(144).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(100).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), [SHORT]);

    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(100).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(300).await;
    r.feed(Dev::Keys, &key(KEY_ACTION, 0));
    assert_eq!(r.events(), [SHORT, SHORT]);
}

#[tokio::test(start_paused = true)]
async fn queued_events_go_before_a_timer_of_the_same_wake_up() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.tick_with(&key(KEY_ACTION, 0)).await;
    assert_eq!(r.events(), [SHORT]);
    r.run(20_000).await;
    assert_eq!(r.events(), []);

    r.feed(Dev::Keys, &key(UP, 1));
    assert_eq!(r.events(), [VOL_UP]);
    r.tick_with(&key(UP, 0)).await;
    r.run(2000).await;
    assert_eq!(r.events(), []);

    r.feed(Dev::Keys, &key(UP, 1));
    r.run(500).await;
    assert_eq!(r.events(), [VOL_UP, VOL_UP]);
    r.tick_with(&key(UP, 0)).await;
    r.run(2000).await;
    assert_eq!(r.events(), []);

    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.tick_with(&key(KEY_VOLUMEDOWN, 1)).await;
    assert_eq!(
        r.events(),
        [InputEvent::Button(Button::VolumeDown, Press::Short), LONG]
    );
}

#[tokio::test(start_paused = true)]
async fn volume_repeats_after_500_ms_every_200_ms_until_release() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(UP, 1));
    assert_eq!(r.events(), [VOL_UP]);
    r.run(499).await;
    assert_eq!(r.events(), []);
    r.run(1).await;
    assert_eq!(r.events(), [VOL_UP]);
    r.run(600).await;
    assert_eq!(r.events(), [VOL_UP; 3]);
    r.feed(Dev::Keys, &key(UP, 2));
    r.feed(Dev::Keys, &key(KEY_VOLUMEDOWN, 0));
    r.run(100).await;
    r.feed(Dev::Keys, &key(UP, 0));
    r.run(2000).await;
    assert_eq!(r.events(), []);
}

#[tokio::test(start_paused = true)]
async fn stuck_keys_are_released_after_10_s() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(UP, 1));
    r.run(20_000).await;
    assert_eq!(r.events().len(), 1 + 48);
    assert!(r.m.repeat_code.is_none());
    assert!(!r.m.timers.is_set(Tick::Repeat));

    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(10_000).await;
    assert_eq!(r.events(), [LONG]);
    assert!(r.m.action_down.is_none());
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(800).await;
    assert_eq!(r.events(), [LONG]);
}

#[tokio::test(start_paused = true)]
async fn syn_dropped_resyncs_keys_from_the_device() {
    let mut r = Rig::new();
    r.feed(Dev::Keys, &key(KEY_ACTION, 1));
    r.run(100).await;
    r.feed(
        Dev::Keys,
        &[
            ev(EV_SYN, SYN_DROPPED, 0),
            ev(EV_KEY, KEY_ACTION, 0),
            ev(EV_KEY, UP, 1),
        ],
    );
    assert_eq!(r.events(), []);
    r.feed(Dev::Keys, &[ev(EV_SYN, SYN_REPORT, 0)]);
    assert_eq!(r.events(), [SHORT]);
    assert!(!r.m.keys_dropped);

    r.feed(Dev::Keys, &key(UP, 1));
    assert_eq!(r.events(), [VOL_UP]);
    let mut held = [0u8; 96];
    held[usize::from(UP / 8)] |= 1 << (UP % 8);
    r.keys = Ok(held);
    r.feed(Dev::Keys, &[ev(EV_SYN, SYN_DROPPED, 0)]);
    r.feed(Dev::Keys, &[ev(EV_SYN, SYN_REPORT, 0)]);
    assert_eq!(r.m.repeat_code, Some(UP));

    r.keys = Err(io::ErrorKind::NotFound.into());
    r.feed(Dev::Keys, &[ev(EV_SYN, SYN_DROPPED, 0)]);
    r.feed(Dev::Keys, &[ev(EV_SYN, SYN_REPORT, 0)]);
    assert!(r.m.repeat_code.is_none());
    r.run(1000).await;
    assert_eq!(r.events(), []);
}

#[tokio::test(start_paused = true)]
async fn mute_switch_and_its_resync() {
    let mut r = Rig::new();
    let mut on = [0u8; 8];
    on[1] = 0x40;
    r.m.read_mute_state(Ok(on), false);
    assert!(r.m.muted.get());
    assert_eq!(r.events(), []);

    r.feed(
        Dev::Mute,
        &[ev(EV_SW, SW_MUTE_DEVICE, 0), ev(EV_SYN, SYN_REPORT, 0)],
    );
    assert!(!r.m.muted.get());
    assert_eq!(r.events(), [InputEvent::Mute(false)]);
    r.feed(Dev::Mute, &key(113, 1));
    assert_eq!(r.events(), []);

    r.sw = Ok(on);
    r.feed(
        Dev::Mute,
        &[ev(EV_SYN, SYN_DROPPED, 0), ev(EV_SW, SW_MUTE_DEVICE, 0)],
    );
    assert_eq!(r.events(), []);
    r.feed(Dev::Mute, &[ev(EV_SYN, SYN_REPORT, 0)]);
    assert!(r.m.muted.get());
    assert_eq!(r.events(), [InputEvent::Mute(true)]);
}

#[tokio::test(start_paused = true)]
async fn bluetooth_mute_gesture_counts_only_press_edges_using_evdev_time() {
    let mut r = Rig::with_keys(KEY_ACTION, KEY_MUTE);
    r.feed(
        Dev::Keys,
        &[
            timed(ev(EV_KEY, KEY_MUTE, 1), 100),
            timed(ev(EV_KEY, KEY_MUTE, 2), 140),
            timed(ev(EV_KEY, KEY_MUTE, 0), 145),
            timed(ev(EV_KEY, KEY_MUTE, 1), 150),
            timed(ev(EV_KEY, KEY_MUTE, 0), 151),
            timed(ev(EV_KEY, KEY_MUTE, 1), 650),
            timed(ev(EV_KEY, KEY_MUTE, 0), 651),
            timed(ev(EV_KEY, KEY_MUTE, 1), 700),
            timed(ev(EV_KEY, KEY_MUTE, 1), 1100),
        ],
    );
    assert_eq!(
        r.events(),
        [
            InputEvent::MuteToggle,
            InputEvent::MuteToggle,
            InputEvent::MuteToggle,
            InputEvent::MuteToggle,
            InputEvent::BluetoothPairing,
            InputEvent::MuteToggle,
        ]
    );
    r.feed(Dev::Keys, &[timed(ev(EV_KEY, KEY_MUTE, 1), 1200)]);
    assert_eq!(r.events(), [InputEvent::MuteToggle]);
}

#[tokio::test(start_paused = true)]
async fn bluetooth_mute_switch_counts_edges_and_resync_resets_the_series() {
    let mut r = Rig::new();
    r.m.read_mute_state(Ok([0; 8]), false);
    let sw = |value, ms| timed(ev(EV_SW, SW_MUTE_DEVICE, value), ms);
    let mut on = [0u8; 8];
    on[1] = 0x40;
    r.sw = Ok(on);
    r.feed(
        Dev::Mute,
        &[
            sw(1, 50),
            sw(1, 100),
            sw(0, 150),
            ev(EV_SYN, SYN_DROPPED, 0),
            sw(1, 200),
            ev(EV_SYN, SYN_REPORT, 0),
            sw(0, 250),
        ],
    );
    assert_eq!(
        r.events(),
        [
            InputEvent::Mute(true),
            InputEvent::Mute(false),
            InputEvent::Mute(true),
            InputEvent::Mute(false),
        ]
    );
    r.feed(
        Dev::Mute,
        &[sw(1, 600), sw(0, 1101), sw(1, 1201), sw(0, 1301)],
    );
    assert_eq!(
        r.events(),
        [
            InputEvent::Mute(true),
            InputEvent::Mute(false),
            InputEvent::Mute(true),
            InputEvent::Mute(false),
        ]
    );
    r.feed(Dev::Mute, &[sw(1, 1351)]);
    assert_eq!(
        r.events(),
        [InputEvent::Mute(true), InputEvent::BluetoothPairing]
    );
}

#[test]
fn event_device_by_name() {
    let devices = "I: Bus=0019 Vendor=0001 Product=0001 Version=0100\n\
                   N: Name=\"gpio-keys\"\n\
                   P: Phys=gpio-keys/input0\n\
                   H: Handlers=kbd event1 \n\
                   B: SW=4000\n\
                   \n\
                   I: Bus=0018 Vendor=0000 Product=0000 Version=0000\n\
                   N: Name=\"aw9610x\"\n\
                   H: Handlers=event2\n\
                   \n\
                   N: Name=\"no-handler\"\n\
                   \n\
                   H: Handlers=event9\n";
    assert_eq!(
        find_event_dev_in(devices, "gpio-keys").as_deref(),
        Some("/dev/input/event1")
    );
    assert_eq!(
        find_event_dev_in(devices, "aw9610x").as_deref(),
        Some("/dev/input/event2")
    );
    assert_eq!(find_event_dev_in(devices, "no-handler"), None);
    assert_eq!(find_event_dev_in(devices, "aw9610"), None);
}

#[test]
fn mute_gpio_is_an_active_low_input() {
    let dir = std::env::temp_dir().join(format!("pulsar-hw-gpio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let line = dir.join("gpio414");
    std::fs::create_dir_all(&line).unwrap();
    let d = dir.to_str().unwrap();
    assert!(open_mute_gpio(d, 415, true).is_none());
    std::fs::write(line.join("value"), "0\n").unwrap();
    std::fs::write(line.join("direction"), "out\n").unwrap();
    assert!(open_mute_gpio(d, 414, true).is_none());
    assert_eq!(
        std::fs::read_to_string(line.join("direction")).unwrap(),
        "out\n"
    );
    std::fs::write(line.join("direction"), "in\n").unwrap();
    let f = open_mute_gpio(d, 414, true).unwrap();
    assert!(gpio_muted(&f).unwrap());
    std::fs::write(line.join("value"), "1\n").unwrap();
    assert!(!gpio_muted(&f).unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test(start_paused = true)]
async fn reopen_timer_fires_every_three_seconds() {
    let mut r = Rig::new();
    r.m.arm_repeating(Tick::Reopen, REOPEN_MS, REOPEN_MS);
    let start = Instant::now();
    assert_eq!(r.m.timers.next().await, Tick::Reopen);
    assert_eq!(start.elapsed(), Duration::from_millis(REOPEN_MS));
    assert_eq!(r.m.timers.next().await, Tick::Reopen);
    assert_eq!(start.elapsed(), Duration::from_millis(2 * REOPEN_MS));
}
