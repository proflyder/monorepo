use std::sync::Arc;
use std::time::Duration;

use home_app_auth::Module;
use home_chat::model::{Message, Role, Status};
use tokio_util::sync::CancellationToken;

use crate::assistants::Upstream;
use crate::chat::hermes::SseParser;
use crate::push::PushApi;

pub const RECONNECT_DELAY: Duration = Duration::from_secs(5);
pub const PUSH_BODY_CHARS: usize = 300;

pub struct PushRelay {
    http: reqwest::Client,
    base: String,
    token: String,
    title: String,
    push: Arc<dyn PushApi>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub link: String,
}

#[must_use]
pub fn notice(title: &str, message: &Message) -> Option<Notice> {
    let finished = message.role == Role::Assistant && message.status == Status::Done;
    let body = home_chat::store::truncate(message.text.trim(), PUSH_BODY_CHARS);
    (finished && !body.is_empty()).then(|| Notice {
        title: title.to_owned(),
        body,
        link: format!(
            "home://chat/session/{}/message/{}",
            message.session_id, message.id
        ),
    })
}

impl PushRelay {
    pub fn new(upstream: &Upstream, title: String, push: Arc<dyn PushApi>) -> Result<Self, String> {
        Ok(Self {
            http: super::http_client()?,
            base: super::base_url(&upstream.url),
            token: upstream.token.clone(),
            title,
            push,
        })
    }

    pub async fn run(self, cancel: CancellationToken) {
        let mut cursor = None;
        loop {
            let outcome = tokio::select! {
                () = cancel.cancelled() => return,
                outcome = self.follow(&mut cursor) => outcome,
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
            .map_err(|error| format!("cursor: {}", error.without_url()))?;
        let page: serde_json::Value =
            serde_json::from_str(&response.text().await.unwrap_or_default())
                .map_err(|_| "cursor: invalid page".to_owned())?;
        page["cursor"]
            .as_i64()
            .ok_or_else(|| "cursor: missing".to_owned())
    }

    async fn follow(&self, cursor: &mut Option<i64>) -> Result<(), String> {
        let after = match *cursor {
            Some(after) => after,
            None => self.current_cursor().await?,
        };
        *cursor = Some(after);
        let mut response = self
            .http
            .get(format!("{}/v1/chat/events?after={after}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| format!("events: {}", error.without_url()))?;
        let mut parser = SseParser::default();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| format!("events: {}", error.without_url()))?
        {
            for (name, data) in parser.push(&String::from_utf8_lossy(&chunk)) {
                self.on_event(&name, &data, cursor);
            }
        }
        Ok(())
    }

    fn on_event(&self, name: &str, data: &str, cursor: &mut Option<i64>) {
        if name != "message" {
            return;
        }
        let Ok(message) = serde_json::from_str::<Message>(data) else {
            return;
        };
        *cursor = Some(cursor.map_or(message.version, |seen| seen.max(message.version)));
        let Some(notice) = notice(&self.title, &message) else {
            return;
        };
        let push = Arc::clone(&self.push);
        tokio::spawn(async move {
            if let Err(error) = push
                .notify_module(
                    Module::Chat,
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
