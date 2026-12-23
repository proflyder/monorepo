use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const SMOKE_TEXT: &str = "Reply with one short sentence. Do not change anything.";
const RETRY_DELAY: Duration = Duration::from_secs(10);

pub struct SmokeOptions {
    pub url: String,
    pub key: String,
    pub text: String,
    pub timeout: Duration,
    pub retry_window: Duration,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Reply(String),
    LoginRequired,
    Degraded(&'static str),
}

pub const PROVIDER_QUOTA: &str = "provider_quota";

async fn attempt(client: &reqwest::Client, options: &SmokeOptions) -> Result<Outcome, String> {
    let base = options.url.trim_end_matches('/');
    let health = client
        .get(format!("{base}/health"))
        .send()
        .await
        .map_err(|error| format!("health: {}", error.without_url()))?;
    let body: Value =
        serde_json::from_str(&health.text().await.unwrap_or_default()).unwrap_or(Value::Null);
    if body["status"] != "ok" {
        return Err(format!("health: unexpected body {body}"));
    }
    if body["login"] == "required" {
        return Ok(Outcome::LoginRequired);
    }
    let request =
        json!({ "messages": [{ "role": "user", "content": options.text }], "stream": false });
    let response = client
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(&options.key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(crate::api::PROBE_HEADER, "smoke")
        .body(request.to_string())
        .send()
        .await
        .map_err(|error| format!("completion: {}", error.without_url()))?;
    let status = response.status().as_u16();
    let body: Value =
        serde_json::from_str(&response.text().await.unwrap_or_default()).unwrap_or(Value::Null);
    match body["agent_failure"]["kind"].as_str() {
        Some("rate_limited") => return Ok(Outcome::Degraded(PROVIDER_QUOTA)),
        Some(kind) => {
            let message = body["agent_failure"]["message"]
                .as_str()
                .unwrap_or_default();
            return Err(format!("completion: agent failure: {kind}: {message}"));
        }
        None => {}
    }
    if status != 200 {
        return Err(format!("completion: HTTP {status}"));
    }
    let reply = body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_owned();
    if reply.is_empty() {
        return Err("completion: empty reply".to_owned());
    }
    Ok(Outcome::Reply(reply))
}

pub async fn run(options: &SmokeOptions) -> Result<Outcome, String> {
    home_tls::install_crypto_provider();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(options.timeout)
        .build()
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + options.retry_window;
    loop {
        match attempt(&client, options).await {
            Ok(Outcome::Degraded(reason)) => {
                eprintln!("{}", json!({ "event": "smoke_degraded", "reason": reason }));
                return Ok(Outcome::Degraded(reason));
            }
            Ok(outcome) => return Ok(outcome),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(error) => {
                eprintln!("{}", json!({ "event": "smoke_retry", "error": error }));
                tokio::time::sleep(RETRY_DELAY).await;
            }
        }
    }
}
