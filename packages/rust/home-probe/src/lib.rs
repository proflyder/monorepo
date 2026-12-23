use std::process::ExitCode;
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(4);

pub fn loopback_url(listen: &str) -> Result<String, String> {
    let invalid = || format!("invalid listen address: {listen}");
    let (host, port) = listen.trim().rsplit_once(':').ok_or_else(invalid)?;
    let port: u16 = port.parse().map_err(|_| invalid())?;
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    Ok(match host {
        "" | "0.0.0.0" | "::" => format!("http://127.0.0.1:{port}"),
        host if host.contains(':') => format!("http://[{host}]:{port}"),
        host => format!("http://{host}:{port}"),
    })
}

pub async fn probe(url: &str, timeout: Duration) -> Result<(), String> {
    home_tls::install_crypto_provider();
    let response = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|error| format!("http client: {error}"))?
        .get(url)
        .send()
        .await
        .map_err(|error| format!("request failed: {error}"))?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "{url} returned HTTP {}",
            response.status().as_u16()
        ));
    }
    Ok(())
}

#[must_use]
pub fn exit_code(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("healthcheck: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use axum::{Router, routing::get};

    use super::{TIMEOUT, loopback_url, probe};

    #[test]
    fn wildcard_listeners_map_to_loopback() {
        for (listen, want) in [
            (":8080", "http://127.0.0.1:8080"),
            ("0.0.0.0:8080", "http://127.0.0.1:8080"),
            ("[::]:8080", "http://127.0.0.1:8080"),
            (":::8080", "http://127.0.0.1:8080"),
            ("127.0.0.1:9090", "http://127.0.0.1:9090"),
            ("[::1]:9090", "http://[::1]:9090"),
        ] {
            assert_eq!(loopback_url(listen).expect(listen), want);
        }
        for listen in ["8080", "nope", "127.0.0.1:", ":port", ":70000"] {
            assert!(loopback_url(listen).is_err(), "{listen}");
        }
    }

    async fn serve(status: StatusCode) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let app = Router::new().route("/healthz", get(move || async move { status }));
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!(
            "{}/healthz",
            loopback_url(&address.to_string()).expect("url")
        )
    }

    #[tokio::test]
    async fn only_http_200_is_healthy() {
        probe(&serve(StatusCode::OK).await, TIMEOUT)
            .await
            .expect("healthy");
        for status in [StatusCode::NO_CONTENT, StatusCode::SERVICE_UNAVAILABLE] {
            let error = probe(&serve(status).await, TIMEOUT)
                .await
                .expect_err("unhealthy");
            assert!(error.contains(status.as_str()), "{error}");
        }
    }

    #[tokio::test]
    async fn a_silent_server_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}/healthz", listener.local_addr().expect("address"));
        assert!(
            probe(&url, std::time::Duration::from_millis(50))
                .await
                .is_err()
        );
    }
}
