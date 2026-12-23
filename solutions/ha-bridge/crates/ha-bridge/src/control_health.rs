use std::process::ExitCode;
use std::time::Duration;

use crate::control_config::ControlConfig;

const TIMEOUT: Duration = Duration::from_secs(4);

pub async fn run_healthcheck() -> ExitCode {
    let config = match ControlConfig::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("healthcheck: configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    let address = match healthcheck_address(&config.listen) {
        Ok(address) => address,
        Err(error) => {
            eprintln!("healthcheck: {error}");
            return ExitCode::FAILURE;
        }
    };
    match check_health(&address).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("healthcheck: {error}");
            ExitCode::FAILURE
        }
    }
}

pub fn healthcheck_address(listen: &str) -> Result<String, String> {
    let Some((host, port)) = crate::control_config::split_host_port(listen.trim()) else {
        return Err(format!("invalid CONTROL_LISTEN: {listen}"));
    };
    let host = match host {
        "" | "0.0.0.0" | "::" => "127.0.0.1",
        other => other,
    };
    if host.contains(':') {
        Ok(format!("http://[{host}]:{port}"))
    } else {
        Ok(format!("http://{host}:{port}"))
    }
}

async fn check_health(address: &str) -> Result<(), String> {
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| "health request failed: build client".to_owned())?;
    let status = client
        .get(format!("{address}/healthz"))
        .send()
        .await
        .map_err(|_| "health request failed".to_owned())?
        .status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("healthz returned HTTP {}", status.as_u16()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_wildcard_listeners_to_loopback() {
        assert_eq!(
            healthcheck_address("127.0.0.1:8099").expect("address"),
            "http://127.0.0.1:8099"
        );
        assert_eq!(
            healthcheck_address("0.0.0.0:8099").expect("address"),
            "http://127.0.0.1:8099"
        );
        assert_eq!(
            healthcheck_address("[::]:8099").expect("address"),
            "http://127.0.0.1:8099"
        );
        assert!(healthcheck_address("8099").is_err());
    }

    #[tokio::test]
    async fn the_probe_follows_healthz() {
        for alive in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let address = format!("http://{}", listener.local_addr().expect("address"));
            let router = crate::catalog_api::health_router(move || alive);
            tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
            assert_eq!(check_health(&address).await.is_ok(), alive);
        }
    }
}
