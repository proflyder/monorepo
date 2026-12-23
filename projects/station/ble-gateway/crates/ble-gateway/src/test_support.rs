use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UnixDatagram;
use tokio::task::JoinHandle;

use crate::cli::Config;
use crate::credentials::Credentials;
use crate::gateway::{Gateway, Timings};
use crate::gatt::{Ble, Bluez, BluezFuture, Characteristic};
use crate::wifi::WpaClient;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn temp_dir(tag: &str) -> PathBuf {
    let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("ble-gateway-{tag}-{}-{unique}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

pub struct FakeWpa {
    path: PathBuf,
    task: JoinHandle<()>,
}

impl FakeWpa {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for FakeWpa {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn fake_wpa<F>(dir: &Path, responder: F) -> FakeWpa
where
    F: Fn(&str) -> String + Send + 'static,
{
    let path = dir.join("wpa.sock");
    let socket = UnixDatagram::bind(&path).expect("bind fake wpa_supplicant");
    let task = tokio::spawn(async move {
        let mut buffer = vec![0u8; 4096];
        loop {
            let Ok((received, peer)) = socket.recv_from(&mut buffer).await else {
                return;
            };
            let command = String::from_utf8_lossy(&buffer[..received])
                .trim_end()
                .to_string();
            let mut reply = responder(&command);
            if !reply.ends_with('\n') {
                reply.push('\n');
            }
            let Some(target) = peer.as_pathname() else {
                continue;
            };
            let _ = socket.send_to(reply.as_bytes(), target).await;
        }
    });
    FakeWpa { path, task }
}

#[derive(Default)]
pub struct FakeBluez {
    calls: Mutex<Vec<&'static str>>,
    restarts: AtomicU64,
    reject_service: AtomicBool,
    reject_advertisement: AtomicBool,
}

impl FakeBluez {
    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().expect("calls").clone()
    }

    pub fn take_calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().expect("calls"))
    }

    pub fn restart(&self) {
        self.restarts.fetch_add(1, Ordering::SeqCst);
    }

    pub fn reject_service(&self, reject: bool) {
        self.reject_service.store(reject, Ordering::SeqCst);
    }

    pub fn reject_advertisement(&self, reject: bool) {
        self.reject_advertisement.store(reject, Ordering::SeqCst);
    }

    fn record(&self, call: &'static str) {
        self.calls.lock().expect("calls").push(call);
    }
}

impl Bluez for FakeBluez {
    fn owner(&self) -> BluezFuture<'_, Option<String>> {
        Box::pin(async move { Some(format!(":1.{}", self.restarts.load(Ordering::SeqCst))) })
    }

    fn publish_service(&self) -> BluezFuture<'_, anyhow::Result<Arc<Characteristic>>> {
        Box::pin(async move {
            self.record("publish");
            anyhow::ensure!(!self.reject_service.load(Ordering::SeqCst), "rejected");
            Ok(Characteristic::detached_status())
        })
    }

    fn withdraw_service(&self) -> BluezFuture<'_, ()> {
        Box::pin(async move { self.record("withdraw") })
    }

    fn advertise(&self) -> BluezFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            self.record("advertise");
            anyhow::ensure!(
                !self.reject_advertisement.load(Ordering::SeqCst),
                "rejected"
            );
            Ok(())
        })
    }

    fn stop_advertising(&self) -> BluezFuture<'_, ()> {
        Box::pin(async move { self.record("stop advertising") })
    }
}

pub struct TestGateway {
    pub gateway: Arc<Gateway>,
    pub dir: PathBuf,
    pub bluez: Arc<FakeBluez>,
    wpa: FakeWpa,
}

impl TestGateway {
    pub fn new<F>(tag: &str, responder: F) -> Self
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        Self::build(tag, false, Timings::default().auto_tick, responder)
    }

    pub fn new_auto<F>(tag: &str, auto_tick: Duration, responder: F) -> Self
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        Self::build(tag, false, auto_tick, responder)
    }

    pub fn new_dry_run(tag: &str) -> Self {
        Self::build(tag, true, Timings::default().auto_tick, |_| {
            "OK".to_string()
        })
    }

    fn build<F>(tag: &str, dry_run: bool, auto_tick: Duration, responder: F) -> Self
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        let dir = temp_dir(tag);
        let wpa = fake_wpa(&dir, responder);
        let config = Config {
            auto_wifi: true,
            log: None,
            token_file: dir.join("token"),
            button: PathBuf::from("/dev/input/event2"),
            dry_run,
            no_button: true,
            force: false,
            test_wpa: false,
            control_addr: String::new(),
            control_token_file: dir.join("control-token"),
            wpa_ctrl: wpa.path().to_path_buf(),
            log_level: "info".to_string(),
        };
        let timings = Timings {
            wifi_apply_timeout: Duration::from_secs(1),
            wifi_poll_interval: Duration::from_millis(1),
            wifi_post_connect_delay: Duration::ZERO,
            auto_tick,
            ..Timings::default()
        };
        let credentials = Arc::new(Credentials::default());
        let bluez = Arc::new(FakeBluez::default());
        let ble = Ble::new(bluez.clone());
        let client = WpaClient::new(wpa.path());
        let gateway = Gateway::new(
            config,
            timings,
            home_secret::Secret::new("123456"),
            credentials,
            ble,
            client,
        );
        Self {
            gateway,
            dir,
            bluez,
            wpa,
        }
    }
}

impl Drop for TestGateway {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl std::fmt::Debug for TestGateway {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TestGateway")
            .field("dir", &self.dir)
            .field("wpa", &self.wpa.path)
            .finish_non_exhaustive()
    }
}
