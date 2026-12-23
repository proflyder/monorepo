use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use home_runtime::Supervisor;
use home_secret::Secret;
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use zbus::Connection;

use crate::cli::Config;
use crate::control;
use crate::credentials::Credentials;
use crate::gatt::{Ble, BluezBus};
use crate::status::Status;
use crate::wifi::{WpaClient, validate_wifi};

pub const TOKEN_DIGITS: usize = 12;
const TOKEN_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone)]
pub struct Timings {
    pub auto_tick: Duration,
    pub disconnect_threshold: Duration,
    pub wifi_apply_timeout: Duration,
    pub wifi_poll_interval: Duration,
    pub wifi_post_connect_delay: Duration,
    pub manual_window: Duration,
    pub token_pause: Duration,
    pub hold_window: Duration,
    pub press_max: Duration,
    pub press_group: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            auto_tick: Duration::from_secs(5),
            disconnect_threshold: Duration::from_secs(20),
            wifi_apply_timeout: Duration::from_secs(20),
            wifi_poll_interval: Duration::from_millis(500),
            wifi_post_connect_delay: Duration::from_secs(3),
            manual_window: Duration::from_secs(15 * 60),
            token_pause: Duration::from_secs(15 * 60),
            hold_window: Duration::from_secs(5),
            press_max: Duration::from_millis(400),
            press_group: Duration::from_millis(1500),
        }
    }
}

#[derive(Default)]
struct TokenGuard {
    failures: u32,
    paused_until: Option<Instant>,
}

pub struct Gateway {
    pub(crate) cfg: Config,
    pub(crate) timings: Timings,
    pub(crate) wpa: WpaClient,
    token: Secret,
    pub(crate) credentials: Arc<Credentials>,
    pub(crate) ble: Ble,
    status_tx: watch::Sender<Status>,
    manual_until: Mutex<Option<Instant>>,
    disconnected_since: Mutex<Option<Instant>>,
    token_guard: Mutex<TokenGuard>,
    pub(crate) applying: AtomicBool,
    ble_lock: AsyncMutex<()>,
    commit_lock: AsyncMutex<()>,
}

impl Gateway {
    pub(crate) fn new(
        cfg: Config,
        timings: Timings,
        token: Secret,
        credentials: Arc<Credentials>,
        ble: Ble,
        wpa: WpaClient,
    ) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            timings,
            wpa,
            token,
            credentials,
            ble,
            status_tx: watch::channel(Status::Idle).0,
            manual_until: Mutex::new(None),
            disconnected_since: Mutex::new(None),
            token_guard: Mutex::default(),
            applying: AtomicBool::new(false),
            ble_lock: AsyncMutex::new(()),
            commit_lock: AsyncMutex::new(()),
        })
    }

    pub async fn start(
        config: Config,
        token: Secret,
        supervisor: Supervisor,
    ) -> anyhow::Result<Arc<Self>> {
        let credentials = Arc::new(Credentials::default());
        let (commit, receiver) = mpsc::channel(8);
        let connection = Connection::system().await.context("system D-Bus")?;
        let ble = Ble::new(Arc::new(BluezBus::new(
            connection.clone(),
            credentials.clone(),
            commit,
        )));
        let wpa = WpaClient::new(&config.wpa_ctrl);
        let gateway = Self::new(
            config.clone(),
            Timings::default(),
            token,
            credentials,
            ble,
            wpa,
        );
        if let Err(error) = connection
            .request_name_with_flags(
                "com.station.gateway",
                zbus::fdo::RequestNameFlags::DO_NOT_QUEUE,
            )
            .await
        {
            warn!(%error, "RequestName com.station.gateway");
        }
        if !config.control_addr.is_empty()
            && let Err(error) = control::start(&gateway, &config, &supervisor).await
        {
            warn!(%error, "control HTTP disabled");
        }
        supervisor.spawn("status", gateway.clone().status_task(supervisor.token()));
        supervisor.spawn(
            "commits",
            gateway.clone().run_commits(receiver, supervisor.token()),
        );
        if !config.no_button {
            let button = gateway.clone();
            let path = config.button.clone();
            let shutdown = supervisor.token();
            supervisor.spawn(
                "button",
                async move { button.run_button(&path, shutdown).await },
            );
        }
        supervisor.spawn("auto", gateway.clone().auto_loop(supervisor.token()));
        gateway.set_status(Status::Idle);
        info!(token = %config.token_file.display(), "station BLE gateway starting");
        if config.force
            && let Err(error) = gateway.enable_ble().await
        {
            warn!(%error, "force enable BLE");
        }
        Ok(gateway)
    }

    pub fn status(&self) -> Status {
        self.status_tx.borrow().clone()
    }

    pub fn set_status(&self, status: Status) {
        if *self.status_tx.borrow() == status {
            return;
        }
        info!(%status, "status");
        self.status_tx.send_replace(status);
    }

    pub fn is_manual(&self) -> bool {
        match self.manual_until.lock() {
            Ok(until) => until.is_some_and(|until| until > Instant::now()),
            Err(error) => {
                warn!(%error, "manual window lock poisoned");
                false
            }
        }
    }

    pub async fn enable_ble(&self) -> Result<(), String> {
        let _guard = self.ble_lock.lock().await;
        if self.ble.advertising() {
            return Ok(());
        }
        self.ble.enable().await.map_err(|error| error.to_string())?;
        self.set_status(Status::Ready);
        Ok(())
    }

    pub async fn disable_ble(&self) {
        let _guard = self.ble_lock.lock().await;
        self.ble.disable().await;
        self.credentials.clear();
        self.set_status(Status::Idle);
    }

    async fn forget_ble_after_bluez_restart(&self) {
        let _guard = self.ble_lock.lock().await;
        if self.ble.forget_after_bluez_restart().await {
            warn!("BlueZ restarted; BLE registration dropped");
        }
    }

    fn setup_paused(&self) -> bool {
        self.token_guard.lock().is_ok_and(|guard| {
            guard
                .paused_until
                .is_some_and(|until| until > Instant::now())
        })
    }

    fn reset_token_guard(&self) {
        if let Ok(mut guard) = self.token_guard.lock() {
            *guard = TokenGuard::default();
        }
    }

    async fn reject_token(&self) {
        warn!("commit rejected: bad token");
        let paused = self.token_guard.lock().is_ok_and(|mut guard| {
            guard.failures += 1;
            let paused = guard.failures >= TOKEN_ATTEMPTS;
            if paused {
                *guard = TokenGuard {
                    failures: 0,
                    paused_until: Some(Instant::now() + self.timings.token_pause),
                };
            }
            paused
        });
        if paused {
            warn!("too many bad tokens; setup window closed");
            self.close_manual().await;
        }
        self.set_status(Status::error("BAD_TOKEN"));
    }

    async fn set_manual(&self, open: bool) {
        match self.manual_until.lock() {
            Ok(mut until) => *until = open.then(|| Instant::now() + self.timings.manual_window),
            Err(error) => warn!(%error, "manual window lock poisoned"),
        }
        if open {
            self.reset_token_guard();
            if let Err(error) = self.enable_ble().await {
                warn!(%error, "enable BLE for manual window");
            }
        } else {
            self.disable_ble().await;
        }
    }

    pub async fn open_manual(&self) {
        self.set_manual(true).await;
    }

    pub async fn close_manual(&self) {
        self.set_manual(false).await;
    }

    pub async fn toggle_manual(&self) {
        self.set_manual(!self.is_manual()).await;
    }

    pub async fn handle_commit(self: &Arc<Self>, value: &[u8]) {
        let command = trim_bytes(value);
        info!(request = %String::from_utf8_lossy(command), "commit request");
        if command.is_empty() {
            return self.set_status(Status::error("EMPTY_COMMIT"));
        }
        if command == b"CANCEL" {
            return self.close_manual().await;
        }
        if self.setup_paused() {
            warn!("commit rejected: setup is paused");
            return self.set_status(Status::error("BAD_TOKEN"));
        }
        let snapshot = self.credentials.snapshot();
        let ssid = trim_bytes(&snapshot.ssid).to_vec();
        let psk = trim_bytes(&snapshot.psk).to_vec();
        if !self.token.ct_eq(trim_bytes(&snapshot.token)) {
            return self.reject_token().await;
        }
        self.reset_token_guard();
        if let Err(code) = validate_wifi(&ssid, &psk) {
            warn!(code, "commit rejected: invalid Wi-Fi credentials");
            return self.set_status(Status::error(code));
        }
        let _guard = self.commit_lock.lock().await;
        self.set_status(Status::Connecting);
        self.apply_wifi(
            &String::from_utf8_lossy(&ssid),
            &String::from_utf8_lossy(&psk),
        )
        .await;
        if self.status() == Status::Connected {
            self.credentials.clear();
        }
    }

    pub async fn run_commits(
        self: Arc<Self>,
        mut receiver: mpsc::Receiver<Vec<u8>>,
        shutdown: CancellationToken,
    ) {
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                frame = receiver.recv() => match frame {
                    Some(frame) => self.handle_commit(&frame).await,
                    None => return,
                },
            }
        }
    }

    pub async fn status_task(self: Arc<Self>, shutdown: CancellationToken) {
        let mut receiver = self.status_tx.subscribe();
        loop {
            let status = receiver.borrow_and_update().clone();
            self.publish_status(&status).await;
            tokio::select! {
                result = receiver.changed() => if result.is_err() { return },
                () = shutdown.cancelled() => {
                    self.publish_status(&self.status()).await;
                    return;
                }
            }
        }
    }

    async fn publish_status(&self, status: &Status) {
        let path = status_path(&self.cfg.token_file);
        if let Err(error) = write_status(&path, status) {
            warn!(%error, path = %path.display(), "write status");
        }
        self.ble.notify_status(status.as_str().as_bytes()).await;
    }

    pub async fn auto_loop(self: Arc<Self>, shutdown: CancellationToken) {
        let mut ticker = tokio::time::interval(self.timings.auto_tick);
        ticker.tick().await;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {}
            }
            self.forget_ble_after_bluez_restart().await;
            if !self.cfg.auto_wifi || self.applying.load(Ordering::SeqCst) {
                continue;
            }
            let connected = self.wpa.state().await == "COMPLETED";
            let down = match self.disconnected_since.lock() {
                Ok(mut since) if connected => {
                    *since = None;
                    false
                }
                Ok(mut since) => {
                    since.get_or_insert_with(Instant::now).elapsed()
                        >= self.timings.disconnect_threshold
                }
                Err(error) => {
                    warn!(%error, "disconnect timer lock poisoned");
                    false
                }
            };
            let manual = self.is_manual();
            if connected && !manual && self.ble.advertising() {
                self.disable_ble().await;
            }
            if ((down && !self.setup_paused()) || manual)
                && !self.ble.advertising()
                && let Err(error) = self.enable_ble().await
            {
                warn!(%error, "auto enable BLE");
            }
        }
    }
}

pub fn trim_bytes(value: &[u8]) -> &[u8] {
    if let Ok(text) = std::str::from_utf8(value) {
        return text.trim().as_bytes();
    }
    let first = value.iter().position(|byte| !byte.is_ascii_whitespace());
    let last = value.iter().rposition(|byte| !byte.is_ascii_whitespace());
    match (first, last) {
        (Some(first), Some(last)) => &value[first..=last],
        _ => &[],
    }
}

pub fn normalize_token(value: &str) -> Option<String> {
    let digits: String = value
        .chars()
        .filter(char::is_ascii_digit)
        .take(TOKEN_DIGITS)
        .collect();
    (!digits.is_empty()).then_some(digits)
}

pub fn status_path(token_file: &Path) -> PathBuf {
    token_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("status")
}

fn write_status(path: &Path, status: &Status) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("{status}\n"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::significant_drop_tightening)]

    use std::time::Duration;

    use super::*;
    use crate::test_support::TestGateway;

    #[test]
    fn trim_bytes_matches_go_trim_space() {
        assert_eq!(trim_bytes(b"  Home\t\n"), b"Home");
        assert_eq!(trim_bytes(" \u{00a0}Home\u{2028} ".as_bytes()), b"Home");
        assert_eq!(trim_bytes(&[b' ', 0xff, b' ']), &[0xff]);
        assert!(trim_bytes(b" \t").is_empty());
    }

    #[test]
    fn normalize_token_keeps_digits_only() {
        assert_eq!(normalize_token("987-654"), Some("987654".to_string()));
        assert_eq!(normalize_token("abc"), None);
        assert_eq!(
            normalize_token("0123456789012"),
            Some("012345678901".to_string())
        );
    }

    #[test]
    fn status_path_follows_token_dir() {
        assert_eq!(
            status_path(Path::new("/data/quasar/ble-gateway/token")),
            PathBuf::from("/data/quasar/ble-gateway/status")
        );
        assert_eq!(status_path(Path::new("token")), PathBuf::from("./status"));
    }

    #[tokio::test]
    async fn status_task_writes_the_file_and_updates_readers() {
        let context = TestGateway::new("status-task", |_| "OK".to_string());
        let gateway = context.gateway.clone();
        let mut receiver = gateway.status_tx.subscribe();
        let task = tokio::spawn(gateway.clone().status_task(CancellationToken::new()));
        gateway.set_status(Status::Ready);
        tokio::time::timeout(Duration::from_secs(2), receiver.changed())
            .await
            .expect("watch update")
            .expect("watch alive");
        assert_eq!(*receiver.borrow(), Status::Ready);
        let path = context.dir.join("status");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::fs::read_to_string(&path).unwrap_or_default().trim() != "READY" {
            assert!(std::time::Instant::now() < deadline, "status not written");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        task.abort();
    }

    #[tokio::test]
    async fn commit_validates_token_and_credentials() {
        let context = TestGateway::new("commit-validation", |_| "OK".to_string());
        let gateway = &context.gateway;
        gateway.handle_commit(&[]).await;
        assert_eq!(gateway.status(), Status::error("EMPTY_COMMIT"));
        gateway
            .credentials
            .set_all(b"Home", b"password123", b"wrong");
        gateway.handle_commit(b"1").await;
        assert_eq!(gateway.status(), Status::error("BAD_TOKEN"));
        gateway.credentials.set_all(b"Home", b"", b"123456");
        gateway.handle_commit(b"1").await;
        assert_eq!(gateway.status(), Status::error("EMPTY_PSK"));
    }

    async fn try_token(gateway: &Arc<Gateway>, token: &[u8]) -> Status {
        gateway.credentials.set_all(b"Home", b"password123", token);
        gateway.handle_commit(b"1").await;
        gateway.status()
    }

    #[tokio::test(start_paused = true)]
    async fn three_bad_tokens_close_the_window_until_the_owner_opens_it() {
        let context = TestGateway::new("token-attempts", |command| match command {
            "STATUS" => "wpa_state=COMPLETED".to_string(),
            "ADD_NETWORK" => "7".to_string(),
            _ => "OK".to_string(),
        });
        let gateway = &context.gateway;
        gateway.open_manual().await;
        for _ in 0..2 {
            assert_eq!(
                try_token(gateway, b"000000").await,
                Status::error("BAD_TOKEN")
            );
            assert!(gateway.ble.advertising());
        }
        assert_eq!(
            try_token(gateway, b"000000").await,
            Status::error("BAD_TOKEN")
        );
        assert!(!gateway.ble.advertising());
        assert!(!gateway.is_manual());
        assert_eq!(
            try_token(gateway, b"123456").await,
            Status::error("BAD_TOKEN")
        );
        gateway.open_manual().await;
        assert_eq!(try_token(gateway, b"123456").await, Status::Connected);
        assert!(
            gateway.credentials.snapshot() == crate::credentials::CredentialSnapshot::default()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_window_reopens_by_itself_only_after_the_pause() {
        let context = TestGateway::new_auto("token-pause", Duration::from_secs(5), |_| {
            "wpa_state=SCANNING".to_string()
        });
        let gateway = context.gateway.clone();
        let auto = tokio::spawn(gateway.clone().auto_loop(CancellationToken::new()));
        let opened = |gateway: Arc<Gateway>| async move {
            let start = Instant::now();
            while !gateway.ble.advertising() {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            start.elapsed()
        };
        assert!(opened(gateway.clone()).await < Duration::from_secs(60));
        for _ in 0..TOKEN_ATTEMPTS {
            try_token(&gateway, b"000000").await;
        }
        assert!(!gateway.ble.advertising());
        assert!(opened(gateway.clone()).await >= gateway.timings.token_pause);
        auto.abort();
    }

    #[tokio::test]
    async fn closing_the_window_forgets_the_written_credentials() {
        let context = TestGateway::new("forget", |_| "OK".to_string());
        let gateway = &context.gateway;
        gateway.open_manual().await;
        gateway.credentials.set_all(b"Home", b"password123", b"1");
        gateway.close_manual().await;
        assert!(
            gateway.credentials.snapshot() == crate::credentials::CredentialSnapshot::default()
        );
    }

    #[tokio::test]
    async fn cancel_commit_only_disables_ble() {
        let context = TestGateway::new("commit-cancel", |_| "OK".to_string());
        context.gateway.set_status(Status::Ready);
        context.gateway.handle_commit(b" CANCEL \n").await;
        assert_eq!(context.gateway.status(), Status::Idle);
    }

    #[tokio::test]
    async fn two_parallel_commits_are_serialised() {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let sink = commands.clone();
        let context = TestGateway::new("commit-serialised", move |command| {
            sink.lock().expect("commands").push(command.to_string());
            match command {
                "STATUS" => "wpa_state=COMPLETED".to_string(),
                "LIST_NETWORKS" => "0\tOld\tany\t[CURRENT]".to_string(),
                "ADD_NETWORK" => "7".to_string(),
                _ => "OK".to_string(),
            }
        });
        let gateway = context.gateway.clone();
        gateway
            .credentials
            .set_all(b"Home", b"password123", b"123456");
        let _ = tokio::join!(gateway.handle_commit(b"1"), gateway.handle_commit(b"1"));
        assert_eq!(gateway.status(), Status::Connected);
        let commands = commands.lock().expect("commands");
        let mut applies = 0;
        let mut in_apply = false;
        for command in commands.iter() {
            if command == "ADD_NETWORK" {
                assert!(!in_apply, "second apply started before the first finished");
                in_apply = true;
                applies += 1;
            } else if command == "SAVE_CONFIG" {
                in_apply = false;
            }
        }
        assert_eq!(applies, 2, "commands: {commands:?}");
    }

    #[tokio::test]
    async fn background_tasks_stop_on_shutdown() {
        let context = TestGateway::new("shutdown", |_| "OK".to_string());
        let gateway = context.gateway.clone();
        let shutdown = CancellationToken::new();
        let (sender, receiver) = mpsc::channel(1);
        let status = tokio::spawn(gateway.clone().status_task(shutdown.clone()));
        let commits = tokio::spawn(gateway.clone().run_commits(receiver, shutdown.clone()));
        let auto = tokio::spawn(gateway.clone().auto_loop(shutdown.clone()));
        drop(sender);
        shutdown.cancel();
        for task in [status, commits, auto] {
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("task must stop")
                .expect("task");
        }
    }

    #[tokio::test]
    async fn outage_start_is_kept_until_wifi_returns() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};

        async fn wait_for(what: &str, condition: impl Fn() -> bool) {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !condition() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{what}"));
        }

        let connected = Arc::new(AtomicBool::new(false));
        let polls = Arc::new(AtomicUsize::new(0));
        let (wifi, counter) = (connected.clone(), polls.clone());
        let context =
            TestGateway::new_auto("auto-outage", Duration::from_millis(5), move |command| {
                if command == "STATUS" {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
                if wifi.load(Ordering::SeqCst) {
                    "wpa_state=COMPLETED".to_string()
                } else {
                    "wpa_state=SCANNING".to_string()
                }
            });
        let gateway = context.gateway.clone();
        let since = || *gateway.disconnected_since.lock().expect("disconnect timer");
        let shutdown = CancellationToken::new();
        let auto = tokio::spawn(gateway.clone().auto_loop(shutdown.clone()));

        wait_for("outage not recorded", || since().is_some()).await;
        let started = since();
        let seen = polls.load(Ordering::SeqCst);
        wait_for("auto loop stalled", || {
            polls.load(Ordering::SeqCst) >= seen + 3
        })
        .await;
        assert_eq!(since(), started, "a tick restarted the outage timer");

        connected.store(true, Ordering::SeqCst);
        wait_for("outage not cleared", || since().is_none()).await;
        shutdown.cancel();
        auto.await.expect("auto loop");
    }

    #[tokio::test]
    async fn an_open_window_survives_a_bluez_restart() {
        let context = TestGateway::new_auto("bluez-restart", Duration::from_millis(5), |_| {
            "wpa_state=COMPLETED".to_string()
        });
        let gateway = context.gateway.clone();
        gateway.open_manual().await;
        assert_eq!(context.bluez.take_calls(), ["publish", "advertise"]);
        context.bluez.restart();
        let shutdown = CancellationToken::new();
        let auto = tokio::spawn(gateway.clone().auto_loop(shutdown.clone()));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !context.bluez.calls().contains(&"advertise") {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("BLE not registered again");
        assert_eq!(
            context.bluez.take_calls(),
            ["stop advertising", "withdraw", "publish", "advertise"]
        );
        shutdown.cancel();
        auto.await.expect("auto loop");
    }

    #[tokio::test]
    async fn manual_window_toggles_ble() {
        let context = TestGateway::new("manual", |_| "OK".to_string());
        let gateway = &context.gateway;
        gateway.open_manual().await;
        assert!(gateway.is_manual());
        assert_eq!(gateway.status(), Status::Ready);
        gateway.close_manual().await;
        assert!(!gateway.is_manual());
        assert_eq!(gateway.status(), Status::Idle);
    }
}
