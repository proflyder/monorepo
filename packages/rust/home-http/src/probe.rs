use std::fmt::Display;
use std::process::ExitCode;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(4);

pub async fn healthcheck<E: Display + Send>(listen: Result<String, E>) -> ExitCode {
    let outcome = match listen {
        Ok(listen) => probe(&listen).await,
        Err(error) => Err(format!("configuration: {error}")),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("healthcheck: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn probe(listen: &str) -> Result<(), String> {
    check_health(&loopback_url(listen)?).await
}

pub fn loopback_url(listen: &str) -> Result<String, String> {
    let invalid = || format!("invalid listen address: {listen:?}");
    let (host, port) = listen.trim().rsplit_once(':').ok_or_else(invalid)?;
    if port.parse::<u16>().is_err() {
        return Err(invalid());
    }
    let host = match host {
        "" | "0.0.0.0" | "[::]" | "::" => "127.0.0.1",
        host if host.contains(':') && !host.starts_with('[') => return Err(invalid()),
        host => host,
    };
    Ok(format!("http://{host}:{port}"))
}

pub async fn check_health(base_url: &str) -> Result<(), String> {
    home_tls::install_crypto_provider();
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|error| format!("http client: {error}"))?;
    let status = client
        .get(format!("{base_url}/healthz"))
        .send()
        .await
        .map_err(|error| format!("/healthz request failed: {error}"))?
        .status();
    if !status.is_success() {
        return Err(format!("/healthz returned HTTP {}", status.as_u16()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::get;

    use super::*;

    #[test]
    fn a_wildcard_listener_is_probed_on_loopback() {
        for (listen, url) in [
            ("0.0.0.0:8099", "http://127.0.0.1:8099"),
            ("[::]:8099", "http://127.0.0.1:8099"),
            (":8099", "http://127.0.0.1:8099"),
            ("192.0.2.7:8099", "http://192.0.2.7:8099"),
            ("[::1]:8099", "http://[::1]:8099"),
        ] {
            assert_eq!(loopback_url(listen).as_deref(), Ok(url));
        }
        for listen in ["8099", "0.0.0.0:", "0.0.0.0:port", "::1:8099"] {
            assert!(loopback_url(listen).is_err(), "{listen}");
        }
    }

    #[tokio::test]
    async fn the_probe_follows_healthz() {
        for (status, healthy) in [
            (StatusCode::OK, true),
            (StatusCode::NO_CONTENT, true),
            (StatusCode::SERVICE_UNAVAILABLE, false),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let listen = listener.local_addr().expect("address").to_string();
            let app = Router::new().route("/healthz", get(move || std::future::ready(status)));
            tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
            assert_eq!(probe(&listen).await.is_ok(), healthy);
        }
    }
}
