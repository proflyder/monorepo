use std::time::Duration;

use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Response};

use super::T3Error;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub fn loopback_client() -> Result<Client, reqwest::Error> {
    home_tls::install_crypto_provider();
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .tls_certs_only([])
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
}

pub async fn send(request: RequestBuilder) -> Result<Response, T3Error> {
    request.send().await.map_err(|error| {
        if error.is_connect() {
            T3Error::NotSent
        } else {
            T3Error::Interrupted
        }
    })
}

pub async fn body(mut response: Response, limit: usize) -> Result<Vec<u8>, T3Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| T3Error::Interrupted)? {
        if body.len() + chunk.len() > limit {
            return Err(T3Error::Unexpected);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
