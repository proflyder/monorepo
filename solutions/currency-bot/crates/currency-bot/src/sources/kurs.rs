use std::time::Duration;

use crate::domain::model::Rates;
use crate::domain::rates;
use crate::pipeline::{BoxFuture, RatesSource};

pub const MAX_RESPONSE_BYTES: usize = 10 << 20;

#[derive(Debug, Clone)]
pub struct Kurs {
    url: String,
    client: reqwest::Client,
}

impl Kurs {
    pub fn new(url: impl Into<String>) -> Result<Self, String> {
        Self::with_timeout(url, Duration::from_secs(20))
    }

    pub fn with_timeout(url: impl Into<String>, timeout: Duration) -> Result<Self, String> {
        let client = home_tls::public_https_client()
            .map_err(|error| format!("http client: {error}"))?
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| format!("http client: {error}"))?;
        Ok(Self {
            url: url.into(),
            client,
        })
    }

    pub async fn fetch_rates(&self) -> Result<Rates, String> {
        let response = self
            .client
            .get(&self.url)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!(
                "kurs.kz returned HTTP {}: kurs.kz fetch error",
                status.as_u16()
            ));
        }
        let body = read_capped(response).await?;
        rates::parse(&String::from_utf8_lossy(&body)).map_err(|error| error.to_string())
    }
}

impl RatesSource for Kurs {
    fn fetch(&self) -> BoxFuture<'_, Result<Rates, String>> {
        Box::pin(self.fetch_rates())
    }
}

async fn read_capped(response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(format!(
                "kurs.kz response exceeds {MAX_RESPONSE_BYTES} bytes: kurs.kz fetch error"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::routing::get;
    use http::{StatusCode, header};

    use super::*;
    use crate::testdata;

    async fn fetch(status: StatusCode, body: String) -> Result<Rates, String> {
        let app = Router::new().route(
            "/",
            get(move || async move { (status, [(header::LOCATION, "/elsewhere")], body) }),
        );
        let app = app.route("/elsewhere", get(|| async { page() }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let result = Kurs::new(format!("http://{address}/"))
            .expect("client")
            .fetch_rates()
            .await;
        server.abort();
        result
    }

    fn page() -> String {
        std::fs::read_to_string(testdata::dir().join("rates").join("kurskz.html"))
            .expect("kurskz.html")
    }

    #[tokio::test]
    async fn a_page_with_rates_is_parsed() {
        let got = fetch(StatusCode::OK, page()).await.expect("rates");
        assert_eq!(got, rates::parse(&page()).expect("fixture"));
    }

    #[tokio::test]
    async fn an_error_status_and_a_redirect_are_refused() {
        for status in [StatusCode::INTERNAL_SERVER_ERROR, StatusCode::FOUND] {
            let error = fetch(status, page()).await.expect_err("status");
            assert!(error.contains(&status.as_u16().to_string()), "{error}");
        }
    }

    #[tokio::test]
    async fn an_oversized_body_is_refused() {
        let body = page() + &" ".repeat(MAX_RESPONSE_BYTES);
        let error = fetch(StatusCode::OK, body).await.expect_err("size");
        assert!(error.contains("exceeds"), "{error}");
    }
}
