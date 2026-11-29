use std::fs;
use std::io::Write;
use std::time::Duration;

use serde_json::{Value, json};

use crate::gojson;

pub const HA_URL: &str = "http://home-assistant-external.monitoring.svc.cluster.local:8123";
pub const HA_AGENT: &str = "conversation.assistant";
pub const SMOKE_TEXT: &str = "Представься одним коротким предложением. Ничего не изменяй.";
pub const TOKEN_FILE: &str = "/run/secrets/ha/token";

fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "<nil>".to_string(),
        other => gojson::marshal(other),
    }
}

pub fn assist_smoke_client(
    ha_url: &str,
    agent: &str,
    text: &str,
    token_file: &str,
    timeout: Duration,
    stdout: &mut dyn Write,
) -> i32 {
    let mut emit = |payload: Value| {
        let _ = writeln!(stdout, "{}", gojson::marshal(&payload));
    };
    let token = match fs::read_to_string(token_file) {
        Ok(token) => token,
        Err(error) => {
            emit(json!({"ok": false, "error": format!("ReadError: {error}")}));
            return 1;
        }
    };
    let body = gojson::marshal(&json!({
        "text": text,
        "language": "ru",
        "agent_id": agent,
    }));
    let url = format!("{}/api/conversation/process", ha_url.trim_end_matches('/'));
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build();
    let client = ureq::Agent::new_with_config(config);
    let response = client
        .post(&url)
        .header("Authorization", &format!("Bearer {}", token.trim()))
        .header("Content-Type", "application/json")
        .send(body.as_str());
    let mut response = match response {
        Ok(response) => response,
        Err(error) => {
            emit(json!({"ok": false, "error": format!("URLError: {error}")}));
            return 1;
        }
    };
    let status = response.status().as_u16();
    let raw = match response.body_mut().read_to_string() {
        Ok(raw) => raw,
        Err(error) => {
            emit(json!({
                "ok": false,
                "status": status,
                "error": format!("ReadError: {error}"),
            }));
            return 1;
        }
    };
    if status != 200 {
        emit(json!({
            "ok": false,
            "status": status,
            "error": format!("HTTPError: {status}"),
        }));
        return 1;
    }
    let data: Value = match serde_json::from_str(&raw) {
        Ok(data) => data,
        Err(error) => {
            emit(json!({
                "ok": false,
                "status": status,
                "error": format!("JSONError: {error}"),
            }));
            return 1;
        }
    };
    let reply = data.get("response").cloned().unwrap_or(Value::Null);
    let speech = reply
        .get("speech")
        .and_then(|speech| speech.get("plain"))
        .and_then(|plain| plain.get("speech"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let response_type = match reply.get("response_type") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => display_value(other),
    };
    if response_type == "error" || speech.trim().is_empty() {
        emit(json!({
            "ok": false,
            "status": status,
            "response_type": response_type,
            "speech": speech,
            "data": reply.get("data").cloned().unwrap_or(Value::Null),
        }));
        return 1;
    }
    emit(json!({"ok": true, "speech": speech}));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    fn serve_once(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("line");
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or_default();
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut request = vec![0u8; length];
            reader.read_exact(&mut request).expect("body");
            let mut stream = stream;
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).expect("reply");
            head + &String::from_utf8_lossy(&request)
        });
        (url, handle)
    }

    fn token() -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("token");
        file.write_all(b"ha-token\n").expect("write");
        file
    }

    #[test]
    fn a_spoken_reply_passes_and_reaches_the_configured_agent() {
        let (url, server) = serve_once(
            200,
            r#"{"response":{"response_type":"action_done","speech":{"plain":{"speech":"Привет"}}}}"#,
        );
        let token = token();
        let mut out = Vec::new();
        let code = assist_smoke_client(
            &url,
            HA_AGENT,
            SMOKE_TEXT,
            &token.path().display().to_string(),
            Duration::from_secs(5),
            &mut out,
        );
        let request = server.join().expect("server");
        assert_eq!(code, 0);
        assert!(request.contains("Bearer ha-token"), "{request}");
        assert!(
            request.contains("\"agent_id\":\"conversation.assistant\""),
            "{request}"
        );
        assert_eq!(
            String::from_utf8(out).expect("utf8").trim(),
            r#"{"ok":true,"speech":"Привет"}"#
        );
    }

    #[test]
    fn an_error_reply_fails_with_the_response_type() {
        let (url, server) = serve_once(
            200,
            r#"{"response":{"response_type":"error","speech":{"plain":{"speech":""}}}}"#,
        );
        let token = token();
        let mut out = Vec::new();
        let code = assist_smoke_client(
            &url,
            HA_AGENT,
            SMOKE_TEXT,
            &token.path().display().to_string(),
            Duration::from_secs(5),
            &mut out,
        );
        server.join().expect("server");
        assert_eq!(code, 1);
        assert!(
            String::from_utf8(out)
                .expect("utf8")
                .contains("\"response_type\":\"error\"")
        );
    }
}
