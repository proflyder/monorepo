use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use tokio::task::LocalSet;

use super::*;
use crate::test_util::{Lines, Radio as WireRadio, absent_lines, link_pair, ybl_image};
use pulsar_zbhci::bytes::put_le16;
use pulsar_zbhci::link::RadioError;

const ROUTER_IMAGE: u32 = 0x5001_0203;
const COORD_IMAGE: u32 = 0x5101_0203;
const GATEWAY: u32 = 0x1500_0351;

#[test]
fn firmware_decisions() {
    use Decision::*;
    let r = Mode::Router;
    assert_eq!(decide(ROUTER_IMAGE, Some(ROUTER_IMAGE), r, 0), Run);
    assert_eq!(decide(0x5000_0001, Some(ROUTER_IMAGE), r, 0), Flash);
    assert_eq!(
        decide(0x5000_0001, Some(ROUTER_IMAGE), r, ROUTER_IMAGE),
        Keep
    );
    assert_eq!(decide(GATEWAY, Some(ROUTER_IMAGE), r, 0), Flash);
    assert_eq!(
        decide(COORD_IMAGE, Some(ROUTER_IMAGE), r, ROUTER_IMAGE),
        Flash
    );
    assert_eq!(
        decide(ROUTER_IMAGE, Some(COORD_IMAGE), Mode::Coordinator, 0),
        Flash
    );
    assert_eq!(decide(0x5000_0001, None, r, 0), Run);
    assert_eq!(decide(GATEWAY, None, r, 0), Flash);
    assert_eq!(decide(0x51FF_FFFF, None, Mode::Coordinator, 0), Run);
    assert_eq!(family_name(GATEWAY), "Yandex's gateway");
    assert_eq!(family_name(ROUTER_IMAGE), "router");
    assert_eq!(family_name(COORD_IMAGE), "coordinator");
    assert_eq!(family_name(0x1234_5678), "unknown");
}

#[derive(Clone)]
enum Fw {
    Runs(u32),
    Loses { replies: u32, version: u32 },
    Silent,
}

struct FakeRadio {
    radios: Rc<RefCell<Vec<(WireRadio, Fw)>>>,
    fws: Rc<RefCell<VecDeque<Fw>>>,
    open_fails: Rc<Cell<bool>>,
}

impl Radio for FakeRadio {
    fn open(&mut self, _: &RadioPaths) -> Result<Link, RadioError> {
        if self.open_fails.get() {
            return Err(RadioError::Open {
                path: String::new(),
                source: io::Error::from_raw_os_error(2),
            });
        }
        let (link, radio) = link_pair(&absent_lines());
        let mut q = self.fws.borrow_mut();
        let fw = if q.len() > 1 {
            q.pop_front()
        } else {
            q.front().cloned()
        };
        self.radios.borrow_mut().push((radio, fw.unwrap()));
        Ok(link)
    }
}

type Gate = Arc<(Mutex<bool>, std::sync::Condvar)>;

struct FakeFlasher {
    flashed: Arc<Mutex<u32>>,
    gate: Gate,
}

impl Flasher for FakeFlasher {
    fn flash(
        &self,
        _: &RadioPaths,
        image: &[u8],
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), FlashError> {
        assert!(crate::flasher::ybl_parse(image).is_ok());
        let (open, cv) = &*self.gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
        drop(open);
        for i in 0..=100 {
            progress(i as f32 / 100.0);
        }
        *self.flashed.lock().unwrap() += 1;
        Ok(())
    }
}

struct Rig {
    radios: Rc<RefCell<Vec<(WireRadio, Fw)>>>,
    fws: Rc<RefCell<VecDeque<Fw>>>,
    flashed: Arc<Mutex<u32>>,
    gate: Gate,
    joined: Rc<Cell<bool>>,
    open_fails: Rc<Cell<bool>>,
    initial: String,
    dir: Lines,
    rx: UnboundedReceiver<ZigbeeEvent>,
    handle: ZigbeeHandle,
    seen: Vec<String>,
}

fn router_info(on: bool) -> Vec<u8> {
    let mut v = vec![0x02, 0x8E, u8::from(on), 0x1A, 0x62];
    v.extend([0xA0; 8]);
    v.extend_from_slice(&[0x4F, 0x21]);
    v.extend([0xB0; 8]);
    v.push(15);
    v
}

fn coord_state() -> Vec<u8> {
    let mut v = vec![2, 0, 15];
    put_le16(&mut v, 0x1A62);
    v.extend_from_slice(&[0; 40]);
    v
}

impl Rig {
    fn spawn(mode: Mode, fws: &[Fw], failed_version: u32, open_fails: bool) -> Self {
        Self::spawn_on(mode, fws, failed_version, open_fails, 0)
    }

    fn spawn_on(
        mode: Mode,
        fws: &[Fw],
        failed_version: u32,
        open_fails: bool,
        deconz_port: u16,
    ) -> Self {
        let open_fails = Rc::new(Cell::new(open_fails));
        let dir = Lines::new();
        let router_image = dir.dir().join("zigbee-router.ybl");
        let coordinator_image = dir.dir().join("zigbee-coordinator.ybl");
        std::fs::write(&router_image, ybl_image(ROUTER_IMAGE)).unwrap();
        std::fs::write(&coordinator_image, ybl_image(COORD_IMAGE)).unwrap();
        let radios: Rc<RefCell<Vec<(WireRadio, Fw)>>> = Rc::default();
        let fws_queue: Rc<RefCell<VecDeque<Fw>>> =
            Rc::new(RefCell::new(fws.iter().cloned().collect()));
        let flashed = Arc::new(Mutex::new(0));
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let radio = FakeRadio {
            radios: radios.clone(),
            fws: fws_queue.clone(),
            open_fails: open_fails.clone(),
        };
        let flasher = FakeFlasher {
            flashed: flashed.clone(),
            gate: gate.clone(),
        };
        let cfg = ZigbeeConfig {
            lines: absent_lines(),
            coordinator_image,
            router_image,
            deconz_port,
            failed_version,
        };
        let (handle, mut rx) = spawn_with(cfg, mode, Box::new(radio), Arc::new(flasher));
        let initial = handle.status().to_string();
        assert_eq!(rx.try_recv(), Ok(ZigbeeEvent::Changed));
        Self {
            gate,
            joined: Rc::new(Cell::new(false)),
            open_fails,
            initial,
            radios,
            fws: fws_queue,
            flashed,
            dir,
            rx,
            handle,
            seen: Vec::new(),
        }
    }

    async fn pump(&mut self) {
        for _ in 0..200 {
            tokio::task::yield_now().await;
            let joined = self.joined.get();
            let mut radios = self.radios.borrow_mut();
            let Some((radio, fw)) = radios.last_mut() else {
                continue;
            };
            while let Some((ty, _)) = radio.read_frame() {
                let version = match fw {
                    Fw::Runs(version) => *version,
                    Fw::Loses { replies, version } => {
                        if *replies > 0 {
                            *replies -= 1;
                            radio.ack(ty, 0);
                            continue;
                        }
                        *version
                    }
                    Fw::Silent => continue,
                };
                radio.ack(ty, 0);
                match ty {
                    0x0900 => {
                        let mut p = version.to_be_bytes().to_vec();
                        p.extend_from_slice(&[0x14, 0x0A, 0x05, 0x80, 0, 0, 2, 0]);
                        radio.send(0x8900, &p);
                    }
                    0x0045 => radio.send(0x8045, &router_info(joined)),
                    0x0A00 => radio.send(0x8A00, &coord_state()),
                    _ => {}
                }
            }
        }
        while let Ok(ev) = self.rx.try_recv() {
            self.seen.push(match ev {
                ZigbeeEvent::Changed => format!("changed {}", self.handle.status()),
                ZigbeeEvent::FlashOutcome { failed_version } => {
                    format!("outcome 0x{failed_version:08x}")
                }
            });
        }
    }

    async fn after_flash(&mut self) {
        *self.gate.0.lock().unwrap() = true;
        self.gate.1.notify_all();
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(5));
            self.pump().await;
            if !self.handle.flashing() {
                return;
            }
        }
        panic!("flash did not finish");
    }

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.seen)
    }

    fn status(&self) -> String {
        self.handle.status().to_string()
    }

    fn opens(&self) -> usize {
        self.radios.borrow().len()
    }
}

async fn local<F: Future<Output = ()>>(f: F) {
    LocalSet::new().run_until(f).await;
}

#[tokio::test(start_paused = true)]
async fn off_does_nothing() {
    local(async {
        let mut r = Rig::spawn(Mode::Off, &[Fw::Runs(GATEWAY)], 0, false);
        assert_eq!(r.initial, "off");
        r.handle.join();
        r.pump().await;
        assert_eq!(r.opens(), 0);
        assert_eq!(r.handle.mode(), Mode::Off);
        assert!(r.take().is_empty());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_that_cannot_be_opened() {
    local(async {
        let r = Rig::spawn(Mode::Router, &[Fw::Silent], 0, true);
        assert_eq!(r.initial, "error: cannot open the radio");
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn router_runs_joins_and_leaves() {
    local(async {
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(ROUTER_IMAGE)], 0, false);
        assert_eq!(r.initial, "starting");
        r.pump().await;
        assert_eq!(
            r.take(),
            [
                "outcome 0x00000000",
                "changed router: not in a network",
                "changed router: not in a network"
            ]
        );
        r.handle.join();
        r.pump().await;
        assert_eq!(r.take(), ["changed router: joining"]);
        r.handle.leave();
        r.pump().await;
        assert!(r.take().is_empty());
        assert_eq!(r.status(), "router: not in a network");
        r.joined.set(true);
        {
            let mut radios = r.radios.borrow_mut();
            let radio = &mut radios.last_mut().unwrap().0;
            let mut joined = router_info(true);
            joined.pop();
            radio.send(0x8906, &joined);
            radio.send(0x8045, &router_info(true));
        }
        r.pump().await;
        assert_eq!(
            r.status(),
            "router: in network 0x1A62 as 0x4F21, channel 15"
        );
        assert!(!r.handle.flashing());
        assert_eq!(*r.flashed.lock().unwrap(), 0);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn other_firmware_is_written_then_identified() {
    local(async {
        let mut r = Rig::spawn(
            Mode::Router,
            &[Fw::Runs(GATEWAY), Fw::Runs(ROUTER_IMAGE)],
            0,
            false,
        );
        r.pump().await;
        assert!(r.handle.flashing());
        assert_eq!(r.take(), ["changed writing Router firmware: 0 %"]);
        r.after_flash().await;
        let seen = r.take();
        let changed = seen.iter().filter(|s| s.starts_with("changed")).count();
        assert_eq!(changed, 20 + 1 + 2, "{seen:?}");
        assert_eq!(
            seen.iter().filter(|s| *s == "outcome 0x00000000").count(),
            1
        );
        assert_eq!(r.status(), "router: not in a network");
        assert!(!r.handle.flashing());
        assert_eq!(*r.flashed.lock().unwrap(), 1);
        assert_eq!(r.opens(), 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn at_most_two_uploads_per_start() {
    local(async {
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(GATEWAY)], 0, false);
        r.pump().await;
        r.after_flash().await;
        r.pump().await;
        assert_eq!(*r.flashed.lock().unwrap(), 2);
        let seen = r.take();
        assert_eq!(
            seen[seen.len() - 2..],
            [
                "outcome 0x50010203".to_owned(),
                "changed error: the radio does not take firmware 0x50010203".to_owned()
            ]
        );
        assert_eq!(r.opens(), 3);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn an_image_given_up_on_is_not_written_again() {
    local(async {
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(GATEWAY)], ROUTER_IMAGE, false);
        r.pump().await;
        assert_eq!(
            r.take(),
            ["changed error: the radio did not take firmware 0x50010203; not written again"]
        );
        assert_eq!(*r.flashed.lock().unwrap(), 0);
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(0x5000_0001)], ROUTER_IMAGE, false);
        r.pump().await;
        assert_eq!(
            r.take(),
            [
                "changed router: not in a network",
                "changed router: not in a network"
            ]
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn silent_radio_is_written_or_asked_again() {
    local(async {
        let mut r = Rig::spawn(
            Mode::Router,
            &[Fw::Silent, Fw::Runs(ROUTER_IMAGE)],
            0,
            false,
        );
        r.pump().await;
        tokio::time::advance(Duration::from_millis(9_999)).await;
        r.pump().await;
        assert!(!r.handle.flashing());
        tokio::time::advance(Duration::from_millis(1)).await;
        r.pump().await;
        assert!(r.handle.flashing());
        r.after_flash().await;
        assert!(r.status().starts_with("router: "), "{}", r.status());

        let mut r = Rig::spawn(Mode::Router, &[Fw::Silent], ROUTER_IMAGE, false);
        r.pump().await;
        tokio::time::advance(Duration::from_millis(10_000)).await;
        r.pump().await;
        assert_eq!(
            r.status(),
            "error: the radio did not take firmware 0x50010203; not written again"
        );
        tokio::time::advance(Duration::from_millis(59_999)).await;
        r.pump().await;
        assert_eq!(r.opens(), 1);
        tokio::time::advance(Duration::from_millis(1)).await;
        r.pump().await;
        assert_eq!(r.opens(), 2);
        assert_eq!(r.status(), "starting");
        let _ = &r.fws;
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn coordinator_runs_with_its_deconz_server() {
    local(async {
        let mut r = Rig::spawn(Mode::Coordinator, &[Fw::Runs(COORD_IMAGE)], 0, false);
        r.pump().await;
        assert_eq!(
            r.take(),
            [
                "outcome 0x00000000",
                "changed coordinator: PAN 0x1A62, channel 15",
                "changed coordinator: PAN 0x1A62, channel 15"
            ]
        );
        drop(r.dir);
    })
    .await;
}

struct NoRadio;
impl Radio for NoRadio {
    fn open(&mut self, _: &RadioPaths) -> Result<Link, RadioError> {
        unreachable!()
    }
}

struct NoFlasher;
impl Flasher for NoFlasher {
    fn flash(&self, _: &RadioPaths, _: &[u8], _: &mut dyn FnMut(f32)) -> Result<(), FlashError> {
        unreachable!()
    }
}

#[test]
fn status_texts() {
    let (ev, _rx) = unbounded_channel();
    let (flash_tx, _frx) = unbounded_channel();
    let mut s = Service {
        cfg: ZigbeeConfig {
            lines: absent_lines(),
            coordinator_image: PathBuf::new(),
            router_image: PathBuf::new(),
            deconz_port: 0,
            failed_version: 0,
        },
        mode: Mode::Coordinator,
        radio: Box::new(NoRadio),
        flasher: Arc::new(NoFlasher),
        shared: Rc::new(Shared {
            status: RefCell::new(Status::Off),
            flashing: Cell::new(false),
        }),
        events: ev,
        state: State::Off,
        flashes: 0,
        timers: Timers::new(),
        thread: None,
        flash_tx,
    };
    assert_eq!(s.status().to_string(), "off");
    let (link, _radio) = link_pair(&absent_lines());
    s.state = State::Starting(Box::new(link));
    assert_eq!(s.status().to_string(), "starting");
    s.state = State::Flashing { progress: 0.374 };
    assert_eq!(s.status().to_string(), "writing Coordinator firmware: 37 %");
    s.state = State::Failed {
        error: "cannot open the deCONZ port".into(),
    };
    assert_eq!(s.status().to_string(), "error: cannot open the deCONZ port");
    let (link, _radio) = link_pair(&absent_lines());
    s.state = State::Running(Role::Coordinator {
        coord: Box::new(Coordinator::new(link)),
        deconz: Box::new(DeconzServer::new(0)),
    });
    assert_eq!(s.status().to_string(), "coordinator: radio not ready");
    let (link, _radio) = link_pair(&absent_lines());
    s.mode = Mode::Router;
    s.state = State::Running(Role::Router(Box::new(Router::new(link))));
    assert_eq!(s.status().to_string(), "router: radio not ready");
}

#[tokio::test(start_paused = true)]
async fn shutdown_during_a_flash_does_not_wait_for_it() {
    local(async {
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(GATEWAY)], 0, false);
        r.pump().await;
        assert!(r.handle.flashing());
        drop(r.handle);
        let start = tokio::time::Instant::now();
        assert!(
            pulsar_core::supervisor()
                .shutdown(Duration::from_secs(3))
                .await
                .is_empty()
        );
        assert_eq!(start.elapsed(), Duration::ZERO);
        *r.gate.0.lock().unwrap() = true;
        r.gate.1.notify_all();
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_lost_firmware_reply_is_asked_for_again() {
    local(async {
        let lost = Fw::Loses {
            replies: 2,
            version: ROUTER_IMAGE,
        };
        let mut r = Rig::spawn(Mode::Router, &[lost], 0, false);
        r.pump().await;
        for _ in 0..2 {
            assert_eq!(r.status(), "starting");
            tokio::time::advance(Duration::from_millis(2500)).await;
            r.pump().await;
        }
        assert_eq!(r.status(), "router: not in a network");
        tokio::time::advance(Duration::from_secs(20)).await;
        r.pump().await;
        assert!(!r.handle.flashing());
        assert_eq!(*r.flashed.lock().unwrap(), 0);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_radio_that_opens_later_is_used() {
    local(async {
        let mut r = Rig::spawn(Mode::Router, &[Fw::Runs(ROUTER_IMAGE)], 0, true);
        r.pump().await;
        tokio::time::advance(Duration::from_secs(60)).await;
        r.pump().await;
        assert_eq!(r.status(), "error: cannot open the radio");
        r.open_fails.set(false);
        tokio::time::advance(Duration::from_secs(60)).await;
        r.pump().await;
        assert_eq!(r.status(), "router: not in a network");
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_deconz_port_that_frees_up_is_used() {
    local(async {
        let taken = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let mut r = Rig::spawn_on(Mode::Coordinator, &[Fw::Runs(COORD_IMAGE)], 0, false, port);
        r.pump().await;
        assert_eq!(r.status(), "error: cannot open the deCONZ port");
        drop(taken);
        tokio::time::advance(Duration::from_secs(60)).await;
        r.pump().await;
        assert!(r.status().starts_with("coordinator: "), "{}", r.status());
    })
    .await;
}
