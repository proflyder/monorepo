use std::time::Duration;

use home_secret::Token;
use home_telegram::Bot;

use crate::pipeline::{BoxFuture, MessageSender, SendError};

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
    fn send<'a>(&'a self, chat_id: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), SendError>> {
        Box::pin(async move {
            self.bot
                .send_message(chat_id, text)
                .await
                .map_err(|error| SendError {
                    is_transient: error.is_transient(),
                    message: error.to_string(),
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::testdata;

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
        let sources = sources(&testdata::crate_dir().join("src"));
        assert!(sources.iter().any(|(path, _)| path.ends_with("app.rs")));
        for (path, source) in sources {
            let production = source.split("#[cfg(test)]").next().unwrap_or(&source);
            for call in POLLING_OWNER_ONLY {
                assert!(
                    !production.contains(call),
                    "{} must not use {call}",
                    path.display()
                );
            }
        }
    }

    fn sources(dir: &Path) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).expect("source directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                found.extend(sources(&path));
            } else {
                let text = std::fs::read_to_string(&path).expect("source");
                found.push((path, text));
            }
        }
        found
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
