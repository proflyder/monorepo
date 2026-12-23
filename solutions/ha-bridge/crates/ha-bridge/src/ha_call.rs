use home_ha::{Error, ErrorKind};
use home_worker::{Event, Outcome};

const DETAIL_LIMIT: usize = 200;

#[must_use]
pub fn status(error: &Error) -> Option<u16> {
    match error {
        Error::Status { status, .. } => Some(*status),
        _ => None,
    }
}

#[must_use]
pub fn is_rejection(error: &Error) -> bool {
    error.kind() == ErrorKind::Permanent && !matches!(status(error), Some(401 | 403))
}

#[must_use]
pub fn may_have_run(error: &Error) -> bool {
    match error {
        Error::Transport { source, .. } => !source.is_connect(),
        Error::Status { status, .. } => *status == 408 || (*status >= 500 && *status != 503),
        _ => false,
    }
}

#[must_use]
pub fn detail(error: &Error) -> String {
    match error {
        Error::Status { op, status, .. } => format!("{op}: status={status}"),
        Error::Transport { op, .. } => format!("{op}: request failed"),
        Error::Decode { op } => format!("{op}: invalid response"),
        Error::Invalid { op, detail } => sanitize(&format!("{op}: {detail}")),
        Error::Certificate { op } => format!("{op}: unusable CA"),
        Error::WebSocket { op } => format!("{op}: websocket failed"),
    }
}

pub fn failure(error: &Error, event: &Event) -> Outcome {
    if is_rejection(error) {
        tracing::error!(%error, "home assistant rejected the call; failing the event");
        return Outcome::Failed(format!(
            "home assistant rejected the call: {}",
            detail(error)
        ));
    }
    if event.is_last_attempt() {
        tracing::error!(%error, attempts = event.attempts, "home assistant call kept failing");
        return Outcome::Failed(format!(
            "home assistant call failed repeatedly: {}",
            detail(error)
        ));
    }
    tracing::warn!(%error, attempts = event.attempts, "home assistant call failed; will retry");
    Outcome::Retry
}

pub fn unavailable(event: &Event, reason: &str) -> Outcome {
    if event.is_last_attempt() {
        tracing::error!(reason, attempts = event.attempts, "event kept failing");
        return Outcome::Failed(format!("{reason} repeatedly"));
    }
    tracing::warn!(reason, attempts = event.attempts, "event will retry");
    Outcome::Retry
}

#[must_use]
pub fn sanitize(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match joined.char_indices().nth(DETAIL_LIMIT) {
        Some((end, _)) => joined[..end].to_owned(),
        None => joined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_collapsed_and_cut_by_characters() {
        assert_eq!(sanitize("  a\n b  "), "a b");
        assert_eq!(sanitize(&"é".repeat(300)).chars().count(), DETAIL_LIMIT);
    }

    #[test]
    fn only_a_refused_request_surely_did_not_run() {
        let status = |status| Error::Status {
            op: "call service",
            status,
            message: String::new(),
        };
        for code in [408, 500, 502, 504] {
            assert!(may_have_run(&status(code)), "{code}");
        }
        for code in [401, 429, 503] {
            assert!(!may_have_run(&status(code)), "{code}");
        }
    }

    #[tokio::test]
    async fn a_timeout_may_have_run_and_a_refused_connection_did_not() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let client = home_ha::Client::new(
            format!("http://{address}"),
            home_secret::Token::new("t"),
            std::time::Duration::from_millis(100),
        )
        .expect("client");
        let call = || {
            client.call_service_on(
                "light",
                "turn_on",
                "light.lamp",
                serde_json::Value::Object(serde_json::Map::new()),
            )
        };
        assert!(may_have_run(&call().await.expect_err("timeout")));
        drop(listener);
        assert!(!may_have_run(&call().await.expect_err("refused")));
    }
}
