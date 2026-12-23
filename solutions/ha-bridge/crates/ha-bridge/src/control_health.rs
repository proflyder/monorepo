use std::process::ExitCode;

use crate::control_config::ControlConfig;

pub async fn run_healthcheck() -> ExitCode {
    home_http::healthcheck(ControlConfig::load().map(|config| config.listen)).await
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn the_probe_follows_healthz() {
        for alive in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let address = format!("http://{}", listener.local_addr().expect("address"));
            let router = crate::catalog_api::health_router(move || alive);
            tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
            assert_eq!(home_http::check_health(&address).await.is_ok(), alive);
        }
    }
}
