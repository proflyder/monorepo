use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::store::Store;
use crate::telegram::TelegramClient;

const COPY_OF: &str = "thread.copy.";
pub const COPY_WAIT: Duration = Duration::from_secs(10);
pub const NO_GROUP_TEXT: &str = "у канала нет связанной группы обсуждения";
pub const GROUP_UNREACHABLE_TEXT: &str = "бот не состоит в группе обсуждения";
pub const COPY_MISSING_TEXT: &str = "копия поста в группе обсуждения не найдена";
pub const COMMENT_FAILED_TEXT: &str = "бот не смог написать в группу обсуждения";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadMode {
    Discussion,
    Channel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Linked {
    pub chat: i64,
    pub group: Option<i64>,
    pub mode: ThreadMode,
    pub error: Option<String>,
}

pub struct Threads {
    client: Arc<TelegramClient>,
    store: Arc<Store>,
    linked: Mutex<BTreeMap<i64, Linked>>,
    forwarded: Notify,
    copy_wait: Duration,
}

impl Threads {
    #[must_use]
    pub fn new(client: Arc<TelegramClient>, store: Arc<Store>) -> Arc<Self> {
        Self::with_copy_wait(client, store, COPY_WAIT)
    }

    #[must_use]
    pub fn with_copy_wait(
        client: Arc<TelegramClient>,
        store: Arc<Store>,
        copy_wait: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            client,
            store,
            linked: Mutex::default(),
            forwarded: Notify::new(),
            copy_wait,
        })
    }

    #[must_use]
    pub fn status(&self) -> Vec<Linked> {
        self.linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn linked(&self, chat: i64) -> Option<Linked> {
        self.linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&chat)
            .cloned()
    }

    #[must_use]
    pub fn groups(&self) -> Vec<i64> {
        self.linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter_map(|linked| linked.group)
            .collect()
    }

    fn set_linked(&self, linked: Linked) {
        if linked.error.is_some() {
            eprintln!(
                "{}",
                json!({ "event": "thread_fallback", "chat": linked.chat, "group": linked.group, "error": linked.error })
            );
        }
        self.linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(linked.chat, linked);
    }

    pub async fn link(&self, chat: i64) -> Linked {
        let channel_only = |group: Option<i64>, error: &str| Linked {
            chat,
            group,
            mode: ThreadMode::Channel,
            error: Some(error.to_owned()),
        };
        let linked = match self.client.get_chat_info(&json!(chat)).await {
            Err(error) => channel_only(None, &error.to_string()),
            Ok(info) => match info["linked_chat_id"].as_i64() {
                None => channel_only(None, NO_GROUP_TEXT),
                Some(group) => match self.client.get_chat_info(&json!(group)).await {
                    Ok(_) => Linked {
                        chat,
                        group: Some(group),
                        mode: ThreadMode::Discussion,
                        error: None,
                    },
                    Err(_) => channel_only(Some(group), GROUP_UNREACHABLE_TEXT),
                },
            },
        };
        self.set_linked(linked.clone());
        linked
    }

    pub fn observe(&self, update: &Value) -> bool {
        let message = &update["message"];
        let Some(group) = message["chat"]["id"].as_i64() else {
            return false;
        };
        let Some(chat) = self
            .linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .find(|linked| linked.group == Some(group))
            .map(|linked| linked.chat)
        else {
            return false;
        };
        let origin = &message["forward_origin"];
        if message["is_automatic_forward"].as_bool() == Some(true)
            && origin["chat"]["id"].as_i64() == Some(chat)
            && let (Some(original), Some(copy)) = (
                origin["message_id"].as_i64(),
                message["message_id"].as_i64(),
            )
        {
            self.remember_copy(chat, original, group, copy);
        }
        true
    }

    fn remember_copy(&self, chat: i64, original: i64, group: i64, copy: i64) {
        if let Err(error) = self.store.set_setting(
            &format!("{COPY_OF}{chat}.{original}"),
            &format!("{group}:{copy}"),
        ) {
            eprintln!(
                "{}",
                json!({ "event": "thread_copy_not_stored", "error": error.to_string() })
            );
        }
        self.forwarded.notify_waiters();
    }

    #[must_use]
    pub fn copy_of(&self, chat: i64, original: i64) -> Option<(i64, i64)> {
        let raw = self
            .store
            .setting(&format!("{COPY_OF}{chat}.{original}"))
            .ok()
            .flatten()?;
        let (group, copy) = raw.split_once(':')?;
        Some((group.parse().ok()?, copy.parse().ok()?))
    }

    async fn wait_copy(&self, chat: i64, original: i64) -> Option<(i64, i64)> {
        let deadline = tokio::time::Instant::now() + self.copy_wait;
        loop {
            let notified = self.forwarded.notified();
            if let Some(copy) = self.copy_of(chat, original) {
                return Some(copy);
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.copy_of(chat, original);
            }
        }
    }

    async fn send(&self, chat: i64, reply_to: i64, text: &str) -> bool {
        let none = Value::Array(Vec::new());
        let parts = crate::markup::split_for_telegram(text, crate::telegram::text::MESSAGE_LIMIT);
        for (index, part) in parts.iter().enumerate() {
            let reply = (index == 0).then_some(reply_to);
            if let Err(error) = self.client.send_rich(chat, part, &none, reply).await {
                eprintln!(
                    "{}",
                    json!({ "event": "thread_comment_not_sent", "chat": chat, "error": error.to_string() })
                );
                return false;
            }
        }
        true
    }

    pub async fn comment(&self, chat: i64, head: i64, text: &str) -> Option<ThreadMode> {
        let linked = match self.linked(chat) {
            Some(linked) => Some(linked),
            None if chat < 0 => Some(self.link(chat).await),
            None => None,
        };
        if let Some(linked) = linked
            && let (ThreadMode::Discussion, Some(group)) = (linked.mode, linked.group)
        {
            match self.wait_copy(chat, head).await {
                Some((copy_group, copy)) if copy_group == group => {
                    if self.send(group, copy, text).await {
                        return Some(ThreadMode::Discussion);
                    }
                    self.set_linked(Linked {
                        mode: ThreadMode::Channel,
                        error: Some(COMMENT_FAILED_TEXT.to_owned()),
                        ..linked
                    });
                }
                _ => {
                    self.set_linked(Linked {
                        error: Some(COPY_MISSING_TEXT.to_owned()),
                        ..linked
                    });
                }
            }
        }
        self.send(chat, head, text)
            .await
            .then_some(ThreadMode::Channel)
    }
}
