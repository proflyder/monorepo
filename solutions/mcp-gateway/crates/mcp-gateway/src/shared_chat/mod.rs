pub mod migration;
pub mod proxy;
pub mod relay;
pub mod sse;

#[cfg(test)]
mod tests;

use std::time::Duration;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub const READ_TIMEOUT: Duration = Duration::from_secs(90);

pub fn http_client() -> Result<reqwest::Client, String> {
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("shared chat client: {error}"))
}

#[must_use]
pub fn base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_owned()
}
