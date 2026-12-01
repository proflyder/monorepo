use std::time::Duration;

use home_secret::Token;
use home_telegram::Bot;

use crate::pipeline::{BoxFuture, MessageSender};

const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct TelegramSender {
    bot: Bot,
}

impl TelegramSender {
    pub fn new(api_url: &str, token: Token) -> Result<Self, String> {
        let bot = Bot::new(api_url, token, TIMEOUT).map_err(|error| error.to_string())?;
        Ok(Self { bot })
    }
}

impl MessageSender for TelegramSender {
    fn send<'a>(&'a self, chat_id: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.bot
                .send_message(chat_id, text)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: [(&str, &str); 5] = [
        ("app.rs", include_str!("app.rs")),
        ("config.rs", include_str!("config.rs")),
        ("pipeline.rs", include_str!("pipeline.rs")),
        ("api/mod.rs", include_str!("api/mod.rs")),
        ("api/history.rs", include_str!("api/history.rs")),
    ];

    const POLLING_OWNER_ONLY: [&str; 6] = [
        "set_webhook",
        "delete_webhook",
        "get_updates",
        "setWebhook",
        "deleteWebhook",
        "getUpdates",
    ];

    #[test]
    fn the_shared_bot_token_is_used_only_to_send_messages() {
        let own = include_str!("telegram.rs");
        let production = own.split("#[cfg(test)]").next().unwrap_or(own);
        for (name, source) in SOURCES.iter().copied().chain([("telegram.rs", production)]) {
            for call in POLLING_OWNER_ONLY {
                assert!(!source.contains(call), "{name} must not use {call}");
            }
        }
    }

    #[tokio::test]
    async fn sending_hits_only_send_message() {
        use std::sync::{Arc, Mutex};

        use axum::Router;
        use axum::extract::{Request, State};

        let paths: Arc<Mutex<Vec<String>>> = Arc::default();
        let app = Router::new()
            .fallback(
                |State(paths): State<Arc<Mutex<Vec<String>>>>, request: Request| async move {
                    paths
                        .lock()
                        .expect("paths")
                        .push(request.uri().path().to_owned());
                    axum::Json(serde_json::json!({"ok": true, "result": {"message_id": 1}}))
                },
            )
            .with_state(Arc::clone(&paths));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let sender = TelegramSender::new(&format!("http://{address}"), Token::new("123:abc"))
            .expect("sender");
        sender.send("-100777", "<b>hi</b>").await.expect("send");
        server.abort();
        let seen = paths.lock().expect("paths").clone();
        assert_eq!(seen, ["/bot123:abc/sendMessage"]);
    }
}
