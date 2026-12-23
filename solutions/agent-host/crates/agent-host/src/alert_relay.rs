use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use home_chat::Chat;
use home_chat::alerts::AlertStatus;
use home_chat::model::{Card as View, Kind, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch as signal};
use tokio_util::sync::CancellationToken;

use crate::conversations::ALERTS_SESSION;
use crate::store::Store;
use crate::telegram::fill;
use crate::threads::{ThreadMode, Threads};
use crate::watch::{Card, ChatRef, ChatStatus, Delivery, text};

const FIRING: &str = "firing";
const SENT_OF: &str = "alert.telegram.";
const HEAD_OF: &str = "alert.head.";
const WARNED_KEY: &str = "alert.telegram.warned";
const CARD_SOURCE: &str = "alerts";
const RETRY: Duration = Duration::from_secs(60);
const RECONCILED_ALERTS: usize = 50;
const RECONCILE_MILLIS: i64 = 24 * 3_600_000;
const RUNBOOK_LABEL: &str = "Runbook";
pub const RESOLVED_TEXT: &str = "✅ Решено";
pub const REOPENED_TEXT: &str = "🔁 Снова горит";
pub const SEVERITY_TEXT: &str = "⚠️ Важность: {old} → {new}";
pub const UPDATED_TEXT: &str = "📝 Обновление";
pub const LAST_UPDATE_TEXT: &str = "🔄 обновлено {at}";
pub const UNDELIVERED_TEXT: &str = "Алерты не доходят в чат {chat}: {error}. Пока они приходят сюда; следующее сообщение об этом будет, только если ошибка пропадёт и вернётся.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Head {
    chat: i64,
    message: i64,
    status: String,
    severity: String,
    #[serde(default)]
    version: i64,
}

fn alert_state(message: &Message) -> (String, String) {
    message.alert.as_ref().map_or_else(
        || (String::new(), String::new()),
        |alert| {
            let status = match alert.status {
                AlertStatus::Firing => FIRING,
                AlertStatus::Resolved => "resolved",
            };
            (status.to_owned(), alert.severity.clone())
        },
    )
}

fn head_key(message: &Message) -> String {
    message
        .alert
        .as_ref()
        .map_or_else(|| message.id.clone(), |alert| alert.fingerprint.clone())
}

#[must_use]
pub fn transition_text(before: (&str, &str), after: (&str, &str)) -> String {
    match (before, after) {
        (("firing", _), ("resolved", _)) => RESOLVED_TEXT.to_owned(),
        (("resolved", _), ("firing", _)) => REOPENED_TEXT.to_owned(),
        ((_, old), (_, new)) if old != new => fill(SEVERITY_TEXT, &[("old", old), ("new", new)]),
        _ => UPDATED_TEXT.to_owned(),
    }
}

fn stamp(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .map(|at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivered {
    Chat(i64),
    Owner,
    Commented(Option<ThreadMode>),
    Skipped,
    Failed,
}

pub struct AlertRelay {
    store: Arc<Store>,
    delivery: Arc<dyn Delivery>,
    owner: i64,
    target: RwLock<Option<ChatRef>>,
    status: Mutex<Option<(ChatStatus, tokio::time::Instant)>>,
    retry: Duration,
    handled: signal::Sender<u64>,
    threads: Option<Arc<Threads>>,
}

#[must_use]
pub fn telegram_text(message: &Message) -> String {
    let mut lines = message.text.trim().lines();
    let mut out = lines
        .next()
        .map(crate::markup::bold_line)
        .unwrap_or_default();
    for line in lines {
        out.push('\n');
        out.push_str(line);
    }
    let runbook = message
        .alert
        .as_ref()
        .map(|alert| alert.runbook_url.trim())
        .filter(|url| crate::markup::is_link_url(url));
    if let Some(url) = runbook {
        out.push('\n');
        out.push_str(&crate::markup::link(RUNBOOK_LABEL, url));
    }
    out
}

impl AlertRelay {
    #[must_use]
    pub fn new(
        store: Arc<Store>,
        delivery: Arc<dyn Delivery>,
        owner: i64,
        target: Option<ChatRef>,
        threads: Option<Arc<Threads>>,
    ) -> Arc<Self> {
        Self::with_retry(store, delivery, owner, target, threads, RETRY)
    }

    #[must_use]
    pub fn with_retry(
        store: Arc<Store>,
        delivery: Arc<dyn Delivery>,
        owner: i64,
        target: Option<ChatRef>,
        threads: Option<Arc<Threads>>,
        retry: Duration,
    ) -> Arc<Self> {
        let (handled, _) = signal::channel(0);
        Arc::new(Self {
            store,
            delivery,
            owner,
            target: RwLock::new(target),
            status: Mutex::new(None),
            retry,
            handled,
            threads,
        })
    }

    #[must_use]
    pub fn target(&self) -> Option<ChatRef> {
        self.target
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_target(&self, target: Option<ChatRef>) {
        let label = target.as_ref().map(ChatRef::label);
        *self.target.write().unwrap_or_else(PoisonError::into_inner) = target;
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        if status.as_ref().map(|(status, _)| status.chat.clone()) != label {
            *status = None;
        }
    }

    #[must_use]
    pub fn handled(&self) -> signal::Receiver<u64> {
        self.handled.subscribe()
    }

    #[must_use]
    pub fn status(&self) -> Value {
        let telegram_chat = self.target().map(|target| {
            self.current(&target).unwrap_or_else(|| ChatStatus {
                chat: target.label(),
                resolved: target.id(),
                ok: false,
                error: Some(text::CHAT_UNCHECKED_TEXT.to_owned()),
            })
        });
        let threads = self
            .current_target_chat()
            .and_then(|chat| self.threads.as_ref()?.linked(chat));
        json!({ "telegram_chat": telegram_chat, "threads": threads })
    }

    fn checked(&self, target: &ChatRef) -> Option<(ChatStatus, tokio::time::Instant)> {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|(status, _)| status.chat == target.label())
    }

    fn current(&self, target: &ChatRef) -> Option<ChatStatus> {
        self.checked(target).map(|(status, _)| status)
    }

    fn set_status(&self, status: ChatStatus) {
        if !status.ok {
            eprintln!(
                "{}",
                json!({ "event": "alert_chat_unavailable", "chat": status.chat, "error": status.error })
            );
        }
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((status, tokio::time::Instant::now()));
    }

    pub async fn check(&self) -> Option<i64> {
        let target = self.target()?;
        let status = match self.delivery.check(&target).await {
            Ok(resolved) => ChatStatus {
                chat: target.label(),
                resolved: Some(resolved),
                ok: true,
                error: None,
            },
            Err(error) => ChatStatus {
                chat: target.label(),
                resolved: target.id(),
                ok: false,
                error: Some(error),
            },
        };
        let usable = status.usable();
        if let (Some(chat), Some(threads)) = (usable, &self.threads) {
            threads.link(chat).await;
        }
        if self.target().map(|now| now.label()) == Some(target.label()) {
            self.set_status(status);
        }
        usable
    }

    async fn route(&self, target: &ChatRef) -> Option<i64> {
        match self.checked(target) {
            Some((status, at)) if status.ok || at.elapsed() < self.retry => status.usable(),
            _ => self.check().await,
        }
    }

    fn current_target_chat(&self) -> Option<i64> {
        let target = self.target()?;
        self.current(&target)?.resolved
    }

    fn handled_version(&self, id: &str) -> Option<i64> {
        self.store
            .setting(&format!("{SENT_OF}{id}"))
            .ok()
            .flatten()
            .and_then(|raw| raw.parse().ok())
    }

    fn set_setting(&self, key: &str, value: &str) {
        if let Err(error) = self.store.set_setting(key, value) {
            eprintln!(
                "{}",
                json!({ "event": "alert_not_linked", "key": key, "error": error.to_string() })
            );
        }
    }

    fn head(&self, key: &str) -> Option<Head> {
        self.store
            .setting(&format!("{HEAD_OF}{key}"))
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
    }

    fn remember(&self, message: &Message, head: &Head) {
        self.set_setting(
            &format!("{HEAD_OF}{}", head_key(message)),
            &serde_json::to_string(head).unwrap_or_default(),
        );
        self.set_setting(
            &format!("{SENT_OF}{}", message.id),
            &message.version.to_string(),
        );
    }

    fn warned(&self) -> bool {
        self.store
            .setting(WARNED_KEY)
            .ok()
            .flatten()
            .is_some_and(|value| !value.is_empty())
    }

    fn set_warned(&self, value: &str) {
        if let Err(error) = self.store.set_setting(WARNED_KEY, value) {
            eprintln!(
                "{}",
                json!({ "event": "alert_warning_not_stored", "error": error.to_string() })
            );
        }
    }

    fn clear_warning(&self) {
        if self.warned() {
            self.set_warned("");
        }
    }

    async fn warn_once(&self, target: &ChatRef) {
        if self.warned() {
            return;
        }
        let error = self
            .current(target)
            .and_then(|status| status.error)
            .unwrap_or_else(|| text::CHAT_SEND_FAILED_TEXT.to_owned());
        let notice = fill(
            UNDELIVERED_TEXT,
            &[("chat", &target.label()), ("error", &error)],
        );
        self.delivery.escalate(&notice).await;
        self.set_warned(&target.label());
    }

    fn mark_undelivered(&self, target: &ChatRef, chat: i64) {
        self.set_status(ChatStatus {
            chat: target.label(),
            resolved: Some(chat),
            ok: false,
            error: Some(text::CHAT_SEND_FAILED_TEXT.to_owned()),
        });
    }

    fn card(&self, message: &Message, chat: Option<i64>) -> Card {
        Card {
            watch: CARD_SOURCE.to_owned(),
            key: message.id.clone(),
            text: telegram_text(message),
            actions: Vec::new(),
            reply_to: None,
            view: View::default(),
            chat,
        }
    }

    async fn post_head(&self, target: &ChatRef, message: &Message) -> Option<(i64, i64)> {
        if let Some(chat) = self.route(target).await {
            if let Some(posted) = self.delivery.card(&self.card(message, Some(chat))).await {
                self.clear_warning();
                if let Some(threads) = &self.threads
                    && threads.linked(chat).is_none()
                {
                    threads.link(chat).await;
                }
                return Some((chat, posted));
            }
            self.mark_undelivered(target, chat);
        }
        let posted = self.delivery.card(&self.card(message, None)).await?;
        self.warn_once(target).await;
        Some((self.owner, posted))
    }

    async fn comment(&self, head: &Head, text: &str) -> Option<ThreadMode> {
        if let Some(threads) = &self.threads {
            return threads.comment(head.chat, head.message, text).await;
        }
        None
    }

    pub async fn deliver(&self, message: &Message) -> Delivered {
        if message.kind != Kind::Alert || message.session_id != ALERTS_SESSION {
            return Delivered::Skipped;
        }
        let Some(target) = self.target() else {
            return Delivered::Skipped;
        };
        if self
            .handled_version(&message.id)
            .is_some_and(|version| version >= message.version)
        {
            return Delivered::Skipped;
        }
        let (status, severity) = alert_state(message);
        if let Some(head) = self.head(&head_key(message)) {
            if head.version > message.version {
                return Delivered::Skipped;
            }
            let shown = format!(
                "{}\n{}",
                telegram_text(message),
                fill(LAST_UPDATE_TEXT, &[("at", &stamp(message.updated_at))])
            );
            let edited = self
                .delivery
                .update_in(head.chat, head.message, &shown, &View::default())
                .await;
            let transition = transition_text((&head.status, &head.severity), (&status, &severity));
            let note = format!(
                "{}\n{}",
                crate::markup::bold_line(&transition),
                telegram_text(message)
            );
            let mode = self.comment(&head, &note).await;
            if !edited && mode.is_none() {
                return Delivered::Failed;
            }
            self.remember(
                message,
                &Head {
                    status,
                    severity,
                    version: message.version,
                    ..head
                },
            );
            return Delivered::Commented(mode);
        }
        let Some((chat, posted)) = self.post_head(&target, message).await else {
            return Delivered::Failed;
        };
        self.remember(
            message,
            &Head {
                chat,
                message: posted,
                status,
                severity,
                version: message.version,
            },
        );
        if chat == self.owner {
            Delivered::Owner
        } else {
            Delivered::Chat(chat)
        }
    }

    pub async fn reconcile(&self, chat: &Chat) {
        let page = match chat.page_for(Some(ALERTS_SESSION), None, Some(RECONCILED_ALERTS), true) {
            Ok(page) => page,
            Err(key) => {
                eprintln!(
                    "{}",
                    json!({ "event": "alerts_not_reconciled", "error": key.as_str() })
                );
                return;
            }
        };
        let since = home_chat::system_now().saturating_sub(RECONCILE_MILLIS);
        let mut latest: BTreeMap<String, Message> = BTreeMap::new();
        for message in page.messages {
            let key = head_key(&message);
            if latest
                .get(&key)
                .is_none_or(|known| known.version < message.version)
            {
                latest.insert(key, message);
            }
        }
        for (key, message) in latest {
            let known = self.head(&key).is_some() || alert_state(&message).0 == FIRING;
            if message.updated_at >= since && known {
                let _delivered = self.deliver(&message).await;
            }
        }
    }

    pub fn spawn(self: &Arc<Self>, chat: &Arc<Chat>, shutdown: CancellationToken) {
        let events = chat.subscribe();
        tokio::spawn(Arc::clone(self).run(Arc::clone(chat), events, shutdown));
    }

    async fn run(
        self: Arc<Self>,
        chat: Arc<Chat>,
        mut events: broadcast::Receiver<home_chat::Event>,
        shutdown: CancellationToken,
    ) {
        let mut retry = tokio::time::interval(self.retry);
        retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let event = tokio::select! {
                () = shutdown.cancelled() => return,
                _ = retry.tick() => {
                    self.reconcile(&chat).await;
                    continue;
                }
                event = events.recv() => event,
            };
            match event {
                Ok(home_chat::Event::Message(message)) => {
                    let _delivered = self.deliver(&message).await;
                }
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    eprintln!(
                        "{}",
                        json!({ "event": "alert_events_lagged", "skipped": skipped })
                    );
                    self.reconcile(&chat).await;
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
            self.handled.send_modify(|count| *count += 1);
        }
    }
}
