use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use home_app_auth::Module;
use home_chat::alerts::AlertStatus;
use home_chat::model::{Message, MessageEvent, Role, Status};
use tokio_util::sync::CancellationToken;

use super::sse::SseParser;
use crate::assistants::Upstream;
use crate::push::PushApi;

pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);
pub const REMEMBERED_PUSHES: usize = 512;

pub struct PushRelay {
    http: reqwest::Client,
    base: String,
    token: String,
    instance: String,
    title: String,
    push: Arc<dyn PushApi>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub module: Module,
    pub title: String,
    pub body: String,
    pub link: String,
}

#[must_use]
pub fn notice(instance: &str, title: &str, message: &Message) -> Option<Notice> {
    let (module, title) = match &message.alert {
        Some(alert) if alert.status == AlertStatus::Firing => (Module::Alerts, alert.push_title()),
        None if message.role == Role::Assistant && message.status == Status::Done => {
            (Module::Chat, title.to_owned())
        }
        _ => return None,
    };
    let body = home_chat::preview::push_body(message);
    (!body.is_empty()).then(|| Notice {
        module,
        title,
        body,
        link: format!(
            "home://chat/session/{}/message/{}?instance={instance}",
            message.session_id, message.id
        ),
    })
}

#[derive(Debug, Default)]
pub struct Progress {
    start: i64,
    pub cursor: i64,
    pushed: VecDeque<i64>,
}

impl Progress {
    #[must_use]
    pub fn starting_at(cursor: i64) -> Self {
        Self {
            start: cursor,
            cursor,
            pushed: VecDeque::new(),
        }
    }

    pub fn accept(&mut self, event: &MessageEvent) -> bool {
        self.cursor = self.cursor.max(event.message.version);
        let Some(version) = event.notify_version else {
            return false;
        };
        if version <= self.start || self.pushed.contains(&version) {
            return false;
        }
        if self.pushed.len() == REMEMBERED_PUSHES {
            self.start = self.pushed.pop_front().unwrap_or_default().max(self.start);
        }
        self.pushed.push_back(version);
        true
    }
}

impl PushRelay {
    pub fn new(
        upstream: &Upstream,
        instance: String,
        title: String,
        push: Arc<dyn PushApi>,
    ) -> Result<Self, String> {
        Ok(Self {
            http: super::http_client()?,
            base: super::base_url(&upstream.url),
            token: upstream.token.clone(),
            instance,
            title,
            push,
        })
    }

    pub async fn run(self, cancel: CancellationToken) {
        let mut progress = None;
        loop {
            let outcome = tokio::select! {
                () = cancel.cancelled() => return,
                outcome = self.follow(&mut progress) => outcome,
            };
            if let Err(reason) = outcome {
                tracing::warn!(
                    event = "chat_push_relay_failed",
                    reason = reason.as_str(),
                    "chat push relay reconnects"
                );
            }
            tokio::select! {
                () = cancel.cancelled() => return,
                () = tokio::time::sleep(RECONNECT_DELAY) => {}
            }
        }
    }

    async fn current_cursor(&self) -> Result<i64, String> {
        let response = self
            .http
            .get(format!("{}/v1/chat/messages?limit=1", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| format!("cursor: {}", error.without_url()))?;
        let page: serde_json::Value =
            serde_json::from_str(&response.text().await.unwrap_or_default())
                .map_err(|_| "cursor: invalid page".to_owned())?;
        page["cursor"]
            .as_i64()
            .ok_or_else(|| "cursor: missing".to_owned())
    }

    pub(super) async fn follow(&self, progress: &mut Option<Progress>) -> Result<(), String> {
        let progress = match progress {
            Some(progress) => progress,
            None => progress.insert(Progress::starting_at(self.current_cursor().await?)),
        };
        let after = progress.cursor;
        let mut response = self
            .http
            .get(format!("{}/v1/chat/events?after={after}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| format!("events: {}", error.without_url()))?;
        let mut parser = SseParser::default();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| format!("events: {}", error.without_url()))?
        {
            for (name, data) in parser.push(&chunk) {
                self.on_event(&name, &data, progress);
            }
        }
        Ok(())
    }

    fn on_event(&self, name: &str, data: &str, progress: &mut Progress) {
        if name != "message" {
            return;
        }
        let Ok(event) = serde_json::from_str::<MessageEvent>(data) else {
            return;
        };
        if !progress.accept(&event) {
            return;
        }
        let Some(notice) = notice(&self.instance, &self.title, &event.message) else {
            return;
        };
        let push = Arc::clone(&self.push);
        tokio::spawn(async move {
            if let Err(error) = push
                .notify_module(
                    notice.module,
                    &notice.title,
                    &notice.body,
                    Some(&notice.link),
                )
                .await
            {
                tracing::warn!(%error, "chat: push failed");
            }
        });
    }
}
