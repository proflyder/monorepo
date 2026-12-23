use std::process::ExitCode;
use std::time::Duration;

use crate::config::Config;

const TIMEOUT: Duration = Duration::from_secs(4);

pub async fn run_healthcheck() -> ExitCode {
    home_http::healthcheck(Config::load().map(|config| config.listen)).await
}

pub async fn run_status() -> ExitCode {
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("status: configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    let address = match home_http::loopback_url(&config.listen) {
        Ok(address) => address,
        Err(error) => {
            eprintln!("status: {error}");
            return ExitCode::FAILURE;
        }
    };
    match status_body(&address, config.station_token.expose()).await {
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
    home_tls::install_crypto_provider();
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|error| format!("http client: {error}"))
}
