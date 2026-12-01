use std::time::Duration;

use jiff::Timestamp;
use serde::Deserialize;

use crate::tools::BoxFuture;

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
pub struct Quote {
    #[serde(default)]
    pub buy: f64,
    #[serde(default)]
    pub sell: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
pub struct Rates {
    #[serde(rename = "usdToKzt", default)]
    pub usd: Quote,
    #[serde(rename = "rubToKzt", default)]
    pub rub: Quote,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub timestamp: Timestamp,
    pub rates: Rates,
}

#[derive(Debug, Deserialize)]
struct RawSnapshot {
    timestamp: String,
    rates: Rates,
}

impl RawSnapshot {
    fn parse(self) -> Option<Snapshot> {
        Some(Snapshot {
            timestamp: self.timestamp.parse().ok()?,
            rates: self.rates,
        })
    }
}

#[derive(Debug, Deserialize)]
struct History {
    #[serde(default)]
    records: Vec<RawSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurrencyError {
    Empty,
    Unavailable(String),
}

impl std::fmt::Display for CurrencyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("no stored rates yet"),
            Self::Unavailable(cause) => formatter.write_str(cause),
        }
    }
}

pub trait CurrencyApi: Send + Sync {
    fn latest(&self) -> BoxFuture<'_, Result<Snapshot, CurrencyError>>;

    fn history(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Snapshot>, CurrencyError>>;

    fn render(&self) -> BoxFuture<'_, Result<String, CurrencyError>>;

    fn check(&self) -> BoxFuture<'_, Result<Option<String>, CurrencyError>>;
}

#[derive(Debug, Deserialize)]
struct Rendered {
    #[serde(default)]
    html: Option<String>,
}

fn rendered_html(text: &str) -> Option<String> {
    serde_json::from_str::<Rendered>(text)
        .ok()
        .and_then(|rendered| rendered.html)
        .filter(|html| !html.trim().is_empty())
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    token: String,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("currency::Client")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

pub const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

impl Client {
    pub fn new(base_url: &str, token: String, timeout: Duration) -> Result<Self, String> {
        home_tls::install_crypto_provider();
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(timeout.max(CHECK_TIMEOUT))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| format!("currency HTTP client: {error}"))?;
        Ok(Self {
            http,
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            token,
        })
    }

    async fn get_text(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<String, CurrencyError> {
        let response = self
            .http
            .get(format!("{}{path}", self.base_url))
            .query(query)
            .bearer_auth(self.token.as_str())
            .send()
            .await
            .map_err(|_| {
                CurrencyError::Unavailable("currency service request failed".to_owned())
            })?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(CurrencyError::Empty);
        }
        if !status.is_success() {
            return Err(CurrencyError::Unavailable(format!(
                "currency service returned HTTP {}",
                status.as_u16()
            )));
        }
        response
            .text()
            .await
            .map_err(|_| CurrencyError::Unavailable("currency service response".to_owned()))
    }
}

fn invalid() -> CurrencyError {
    CurrencyError::Unavailable("currency service returned invalid JSON".to_owned())
}

impl CurrencyApi for Client {
    fn latest(&self) -> BoxFuture<'_, Result<Snapshot, CurrencyError>> {
        Box::pin(async move {
            let text = self.get_text("/api/latest", &[]).await?;
            serde_json::from_str::<RawSnapshot>(&text)
                .ok()
                .and_then(RawSnapshot::parse)
                .ok_or_else(invalid)
        })
    }

    fn history(
        &self,
        from: Timestamp,
        to: Timestamp,
    ) -> BoxFuture<'_, Result<Vec<Snapshot>, CurrencyError>> {
        Box::pin(async move {
            let text = self
                .get_text(
                    "/api/history",
                    &[("from", from.to_string()), ("to", to.to_string())],
                )
                .await?;
            let history = serde_json::from_str::<History>(&text).map_err(|_| invalid())?;
            Ok(history
                .records
                .into_iter()
                .filter_map(RawSnapshot::parse)
                .collect())
        })
    }

    fn render(&self) -> BoxFuture<'_, Result<String, CurrencyError>> {
        Box::pin(async move {
            let text = self.get_text("/api/render", &[]).await?;
            rendered_html(&text).ok_or_else(invalid)
        })
    }

    fn check(&self) -> BoxFuture<'_, Result<Option<String>, CurrencyError>> {
        Box::pin(async move {
            let response = self
                .http
                .post(format!("{}/api/trigger", self.base_url))
                .bearer_auth(self.token.as_str())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body("{}")
                .send()
                .await
                .map_err(|_| {
                    CurrencyError::Unavailable("currency service request failed".to_owned())
                })?;
            let status = response.status();
            if !status.is_success() {
                return Err(CurrencyError::Unavailable(format!(
                    "currency service returned HTTP {}",
                    status.as_u16()
                )));
            }
            let text = response.text().await.unwrap_or_default();
            Ok(rendered_html(&text))
        })
    }
}
