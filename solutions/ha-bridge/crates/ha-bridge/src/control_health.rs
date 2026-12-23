use std::process::ExitCode;

use crate::control_config::ControlConfig;

pub async fn run_healthcheck() -> ExitCode {
    home_probe::exit_code(check().await)
}

async fn check() -> Result<(), String> {
    let config = ControlConfig::load().map_err(|error| format!("configuration: {error}"))?;
    let url = home_probe::loopback_url(&config.listen)?;
    home_probe::probe(&format!("{url}/healthz"), home_probe::TIMEOUT).await
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn the_probe_follows_healthz() {
        for alive in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let url = format!("http://{}/healthz", listener.local_addr().expect("address"));
            let router = crate::catalog_api::health_router(move || alive);
            tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
            let outcome = home_probe::probe(&url, home_probe::TIMEOUT).await;
            assert_eq!(outcome.is_ok(), alive);
        }
    }
}
