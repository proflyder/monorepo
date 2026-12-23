use std::time::Duration;

use serde_json::{Value, json};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_SLACK: Duration = Duration::from_secs(15);
const RATE_LIMIT_ATTEMPTS: u32 = 3;
const RATE_LIMIT_WAIT: Duration = Duration::from_secs(30);
const TYPING_METHOD: &str = "sendChatAction";

#[derive(Debug, thiserror::Error)]
pub enum TelegramError {
    #[error("telegram transport: {0}")]
    Transport(String),
    #[error("telegram {method}: {description}")]
    Api {
        method: &'static str,
        code: i64,
        description: String,
        retry_after: Option<Duration>,
    },
    #[error("telegram {0}: malformed response")]
    Decode(&'static str),
}

impl TelegramError {
    #[must_use]
    pub const fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Api { retry_after, .. } => *retry_after,
            Self::Transport(_) | Self::Decode(_) => None,
        }
    }

    #[must_use]
    pub fn is_not_modified(&self) -> bool {
        matches!(self, Self::Api { description, .. } if description.contains("message is not modified"))
    }

    #[must_use]
    pub fn is_unparsable_markup(&self) -> bool {
        matches!(self, Self::Api { code: 400, description, .. } if description.contains("can't parse entities"))
    }
}

pub struct TelegramClient {
    http: reqwest::Client,
    base: String,
}

impl std::fmt::Debug for TelegramClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TelegramClient")
            .finish_non_exhaustive()
    }
}

impl TelegramClient {
    pub fn new(
        api_url: &str,
        token: &str,
        proxy: Option<&str>,
        poll_timeout: Duration,
    ) -> Result<Self, TelegramError> {
        let builder = if api_url.starts_with("https://") {
            home_tls::public_https_client()
                .map_err(|error| TelegramError::Transport(error.to_string()))?
        } else {
            home_tls::install_crypto_provider();
            reqwest::Client::builder()
        };
        let builder = match proxy {
            Some(proxy) => builder.proxy(
                reqwest::Proxy::all(proxy)
                    .map_err(|error| TelegramError::Transport(error.without_url().to_string()))?,
            ),
            None => builder.no_proxy(),
        };
        let http = builder
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(poll_timeout + REQUEST_SLACK)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| TelegramError::Transport(error.without_url().to_string()))?;
        Ok(Self {
            http,
            base: format!("{}/bot{token}", api_url.trim_end_matches('/')),
        })
    }

    async fn call(&self, method: &'static str, body: &Value) -> Result<Value, TelegramError> {
        let mut attempt = 1;
        loop {
            let result = self.call_once(method, body).await;
            let pause = result
                .as_ref()
                .err()
                .and_then(TelegramError::retry_after)
                .filter(|pause| *pause <= RATE_LIMIT_WAIT)
                .filter(|_| attempt < RATE_LIMIT_ATTEMPTS && method != TYPING_METHOD);
            let Some(pause) = pause else {
                return result;
            };
            tokio::time::sleep(pause).await;
            attempt += 1;
        }
    }

    async fn call_once(&self, method: &'static str, body: &Value) -> Result<Value, TelegramError> {
        let response = self
            .http
            .post(format!("{}/{method}", self.base))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|error| TelegramError::Transport(error.without_url().to_string()))?;
        let text = response
            .text()
            .await
            .map_err(|error| TelegramError::Transport(error.without_url().to_string()))?;
        let value: Value =
            serde_json::from_str(&text).map_err(|_| TelegramError::Decode(method))?;
        if value["ok"].as_bool() == Some(true) {
            return Ok(value["result"].clone());
        }
        Err(TelegramError::Api {
            method,
            code: value["error_code"].as_i64().unwrap_or_default(),
            description: value["description"].as_str().unwrap_or_default().to_owned(),
            retry_after: value["parameters"]["retry_after"]
                .as_u64()
                .map(Duration::from_secs),
        })
    }

    pub async fn get_updates(
        &self,
        offset: i64,
        timeout: Duration,
    ) -> Result<Vec<Value>, TelegramError> {
        let body = json!({ "offset": offset, "timeout": timeout.as_secs(), "allowed_updates": ["message", "callback_query"] });
        match self.call("getUpdates", &body).await? {
            Value::Array(updates) => Ok(updates),
            _ => Err(TelegramError::Decode("getUpdates")),
        }
    }

    pub async fn send_message(
        &self,
        chat: i64,
        text: &str,
        reply_to: Option<i64>,
    ) -> Result<i64, TelegramError> {
        let mut body = json!({ "chat_id": chat, "text": text, "link_preview_options": { "is_disabled": true } });
        if let Some(reply_to) = reply_to {
            body["reply_parameters"] =
                json!({ "message_id": reply_to, "allow_sending_without_reply": true });
        }
        let result = self.call("sendMessage", &body).await?;
        result["message_id"]
            .as_i64()
            .ok_or(TelegramError::Decode("sendMessage"))
    }

    pub async fn send_choices(
        &self,
        chat: i64,
        text: &str,
        keyboard: &Value,
    ) -> Result<i64, TelegramError> {
        let body = json!({ "chat_id": chat, "text": text, "reply_markup": { "inline_keyboard": keyboard } });
        let result = self.call("sendMessage", &body).await?;
        result["message_id"]
            .as_i64()
            .ok_or(TelegramError::Decode("sendMessage"))
    }

    pub async fn get_chat_info(&self, chat: &Value) -> Result<Value, TelegramError> {
        self.call("getChat", &json!({ "chat_id": chat })).await
    }

    pub async fn get_chat(&self, chat: &Value) -> Result<i64, TelegramError> {
        let result = self.get_chat_info(chat).await?;
        result["id"]
            .as_i64()
            .ok_or(TelegramError::Decode("getChat"))
    }

    pub async fn send_rich(
        &self,
        chat: impl serde::Serialize,
        part: &crate::markup::Part,
        keyboard: &Value,
        reply_to: Option<i64>,
    ) -> Result<i64, TelegramError> {
        let mut body = json!({
            "chat_id": chat,
            "text": part.html,
            "parse_mode": "HTML",
            "link_preview_options": { "is_disabled": true },
        });
        if keyboard.as_array().is_some_and(|rows| !rows.is_empty()) {
            body["reply_markup"] = json!({ "inline_keyboard": keyboard });
        }
        if let Some(reply_to) = reply_to {
            body["reply_parameters"] =
                json!({ "message_id": reply_to, "allow_sending_without_reply": true });
        }
        let result = match self.call("sendMessage", &body).await {
            Err(error) if error.is_unparsable_markup() => {
                body["text"] = Value::String(part.plain.clone());
                if let Some(fields) = body.as_object_mut() {
                    fields.remove("parse_mode");
                }
                self.call("sendMessage", &body).await?
            }
            other => other?,
        };
        result["message_id"]
            .as_i64()
            .ok_or(TelegramError::Decode("sendMessage"))
    }

    pub async fn answer_callback(&self, id: &str, text: &str) -> Result<(), TelegramError> {
        self.call(
            "answerCallbackQuery",
            &json!({ "callback_query_id": id, "text": text }),
        )
        .await
        .map(|_| ())
    }

    pub async fn edit_message(
        &self,
        chat: i64,
        message: i64,
        text: &str,
    ) -> Result<(), TelegramError> {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "text": text,
            "link_preview_options": { "is_disabled": true },
        });
        match self.call("editMessageText", &body).await {
            Err(error) if error.is_not_modified() => Ok(()),
            other => other.map(|_| ()),
        }
    }

    pub async fn edit_rich(
        &self,
        chat: impl serde::Serialize,
        message: i64,
        part: &crate::markup::Part,
        keyboard: &Value,
    ) -> Result<(), TelegramError> {
        let mut body = json!({
            "chat_id": chat,
            "message_id": message,
            "text": part.html,
            "parse_mode": "HTML",
            "link_preview_options": { "is_disabled": true },
            "reply_markup": { "inline_keyboard": keyboard },
        });
        let first = self.call("editMessageText", &body).await;
        let result = match first {
            Err(error) if error.is_unparsable_markup() => {
                body["text"] = Value::String(part.plain.clone());
                if let Some(fields) = body.as_object_mut() {
                    fields.remove("parse_mode");
                }
                self.call("editMessageText", &body).await
            }
            other => other,
        };
        match result {
            Err(error) if error.is_not_modified() => Ok(()),
            other => other.map(|_| ()),
        }
    }

    pub async fn edit_keyboard(
        &self,
        chat: impl serde::Serialize,
        message: i64,
        keyboard: &Value,
    ) -> Result<(), TelegramError> {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "reply_markup": { "inline_keyboard": keyboard },
        });
        match self.call("editMessageReplyMarkup", &body).await {
            Err(error) if error.is_not_modified() => Ok(()),
            other => other.map(|_| ()),
        }
    }

    pub async fn send_typing(&self, chat: i64) -> Result<(), TelegramError> {
        self.call(
            TYPING_METHOD,
            &json!({ "chat_id": chat, "action": "typing" }),
        )
        .await
        .map(|_| ())
    }

    pub async fn leave_chat(&self, chat: i64) -> Result<(), TelegramError> {
        self.call("leaveChat", &json!({ "chat_id": chat }))
            .await
            .map(|_| ())
    }

    pub async fn delete_my_commands(&self, scope: &str) -> Result<(), TelegramError> {
        self.call("deleteMyCommands", &json!({ "scope": { "type": scope } }))
            .await
            .map(|_| ())
    }

    pub async fn set_my_commands(
        &self,
        scope: &str,
        commands: &[(String, String)],
    ) -> Result<(), TelegramError> {
        let commands: Vec<Value> = commands
            .iter()
            .map(|(command, description)| json!({ "command": command, "description": description }))
            .collect();
        self.call(
            "setMyCommands",
            &json!({ "scope": { "type": scope }, "commands": commands }),
        )
        .await
        .map(|_| ())
    }
}
