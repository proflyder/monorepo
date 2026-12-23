use std::process::ExitCode;

use crate::config::Config;

pub async fn run_healthcheck() -> ExitCode {
    home_probe::exit_code(check().await)
}

async fn check() -> Result<(), String> {
    let config = Config::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.listen)?;
    home_probe::probe(&format!("{url}/healthz"), home_probe::TIMEOUT).await
}

pub async fn run_status() -> ExitCode {
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("status: configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    let url = match home_probe::loopback_url(&config.listen) {
        Ok(url) => url,
        Err(error) => {
            eprintln!("status: {error}");
            return ExitCode::FAILURE;
        }
    };
    match status_body(&url, config.station_token.expose()).await {
        Ok(body) => {
            print!("{body}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("status: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn status_body(base_url: &str, token: &str) -> Result<String, String> {
    let client = client()?;
    let response = client
        .post(format!(
            "{}/home.v1.IntercomService/GetStatus",
            base_url.trim_end_matches('/')
        ))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
        .body("{}")
        .send()
        .await
        .map_err(|error| format!("GetStatus request failed: {error}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("GetStatus response: {error}"))?;
    if status != reqwest::StatusCode::OK {
        return Err(format!("GetStatus returned HTTP {}", status.as_u16()));
    }
    Ok(body)
}

fn client() -> Result<reqwest::Client, String> {
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(home_probe::TIMEOUT)
        .build()
        .map_err(|error| format!("http client: {error}"))
}
