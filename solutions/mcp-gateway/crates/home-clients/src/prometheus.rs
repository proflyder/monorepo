use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Error, build_http, decode, normalize_base_url};

const DEFAULT_LIMIT: usize = 20;
const MAX_BODY_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    pub value: f64,
    #[serde(default)]
    pub raw: String,
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base_url: String,
}

impl Client {
    pub fn new(base_url: impl Into<String>, timeout: Duration) -> Result<Self, Error> {
        Ok(Self {
            http: build_http("prometheus query", timeout)?,
            base_url: normalize_base_url(&base_url.into()),
        })
    }

    pub async fn query(&self, promql: &str, limit: usize) -> Result<Vec<Sample>, Error> {
        const OP: &str = "prometheus query";
        if promql.trim().is_empty() {
            return Err(Error::Invalid {
                operation: OP,
                detail: "promql is required",
            });
        }
        let limit = if limit == 0 { DEFAULT_LIMIT } else { limit };
        let response = self
            .http
            .get(format!("{}/api/v1/query", self.base_url))
            .query(&[("query", promql)])
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|source| Error::Transport {
                operation: OP,
                source,
            })?;
        let status = response.status().as_u16();
        let body = response.bytes().await.map_err(|source| Error::Transport {
            operation: OP,
            source,
        })?;
        let rejected = (400..500).contains(&status);
        if status != 200 && !rejected {
            return Err(Error::Status {
                operation: OP,
                status,
            });
        }
        let decoded: ApiResponse = match decode(OP, &body, MAX_BODY_BYTES) {
            Err(_) if rejected => {
                return Err(Error::Status {
                    operation: OP,
                    status,
                });
            }
            decoded => decoded?,
        };
        if rejected && decoded.error.is_empty() {
            return Err(Error::Status {
                operation: OP,
                status,
            });
        }
        if rejected || decoded.status != "success" {
            return Err(Error::Api {
                operation: OP,
                detail: format!("{} {}", decoded.error_type, decoded.error)
                    .trim()
                    .to_owned(),
            });
        }
        series(OP, decoded.data)?
            .into_iter()
            .take(limit)
            .map(|item| sample(OP, item))
            .collect()
    }
}

fn series(operation: &'static str, data: ApiData) -> Result<Vec<RawSample>, Error> {
    let decode = |source| Error::Decode { operation, source };
    match data.result_type.as_str() {
        "matrix" => Err(Error::Invalid {
            operation,
            detail: "a range vector has no single value; wrap it in a function such as rate() or last_over_time()",
        }),
        "string" => Err(Error::Invalid {
            operation,
            detail: "a string result is not supported",
        }),
        "scalar" => Ok(vec![RawSample {
            metric: BTreeMap::new(),
            value: serde_json::from_value(data.result).map_err(decode)?,
        }]),
        _ => serde_json::from_value(data.result).map_err(decode),
    }
}

fn sample(operation: &'static str, item: RawSample) -> Result<Sample, Error> {
    let raw = item
        .value
        .get(1)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let value = raw.parse::<f64>().map_err(|_| Error::Api {
        operation,
        detail: format!("sample value {raw:?} is not a number"),
    })?;
    Ok(Sample {
        labels: item.metric,
        value,
        raw,
    })
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    #[serde(default)]
    status: String,
    #[serde(default, rename = "errorType")]
    error_type: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    data: ApiData,
}

#[derive(Debug, Deserialize)]
struct ApiData {
    #[serde(default, rename = "resultType")]
    result_type: String,
    #[serde(default = "no_result")]
    result: serde_json::Value,
}

impl Default for ApiData {
    fn default() -> Self {
        Self {
            result_type: String::new(),
            result: no_result(),
        }
    }
}

fn no_result() -> serde_json::Value {
    serde_json::Value::Array(Vec::new())
}

#[derive(Debug, Deserialize)]
struct RawSample {
    #[serde(default)]
    metric: BTreeMap<String, String>,
    #[serde(default)]
    value: Vec<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::get;

    use super::*;

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn instant_query_keeps_labels_order_and_limit() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let app = Router::new()
            .route(
                "/api/v1/query",
                get(
                    |State(seen): State<Arc<std::sync::Mutex<Vec<String>>>>,
                     axum::extract::Query(params): axum::extract::Query<
                        std::collections::HashMap<String, String>,
                    >| async move {
                        seen.lock().expect("lock").push(params["query"].clone());
                        axum::Json(serde_json::json!({
                            "status": "success",
                            "data": {
                                "resultType": "vector",
                                "result": [
                                    {"metric": {"job": "scheduler"}, "value": [1730000000i64, "0"]},
                                    {"metric": {"job": "piper"}, "value": [1730000000i64, "1"]},
                                    {"metric": {"job": "extra"}, "value": [1730000000i64, "2"]}
                                ]
                            }
                        }))
                    },
                ),
            )
            .with_state(seen.clone());
        let base = serve(app).await;
        let client = Client::new(format!("{base}/"), Duration::from_secs(5)).expect("client");
        let samples = client
            .query(r#"up{job=~"scheduler|piper"}"#, 2)
            .await
            .expect("query");
        assert_eq!(
            seen.lock().expect("lock").as_slice(),
            [r#"up{job=~"scheduler|piper"}"#]
        );
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].value, 0.0);
        assert_eq!(samples[1].value, 1.0);
        assert_eq!(samples[0].labels["job"], "scheduler");
        assert_eq!(samples[0].raw, "0");
    }

    #[tokio::test]
    async fn an_unparsable_value_is_an_error() {
        let app = Router::new().route(
            "/api/v1/query",
            get(|| async {
                axum::Json(serde_json::json!({
                    "status": "success",
                    "data": {"result": [{"metric": {}, "value": [1i64, "NaN-ish"]}]}
                }))
            }),
        );
        let base = serve(app).await;
        let client = Client::new(base, Duration::from_secs(5)).expect("client");
        let error = client.query("up", 10).await.expect_err("bad value");
        assert!(error.to_string().contains("NaN-ish"), "{error}");
    }

    async fn answer(status: StatusCode, body: serde_json::Value) -> Result<Vec<Sample>, Error> {
        let app = Router::new().route(
            "/api/v1/query",
            get(move || async move { (status, axum::Json(body)) }),
        );
        Client::new(serve(app).await, Duration::from_secs(5))
            .expect("client")
            .query("q", 10)
            .await
    }

    #[tokio::test]
    async fn result_types_are_told_apart() {
        let matrix = answer(
            StatusCode::OK,
            serde_json::json!({"status": "success", "data": {"resultType": "matrix", "result": [
                {"metric": {"job": "a"}, "values": [[1i64, "1"], [2i64, "1"]]}
            ]}}),
        )
        .await
        .expect_err("matrix");
        assert!(matrix.to_string().contains("range vector"), "{matrix}");
        let scalar = answer(
            StatusCode::OK,
            serde_json::json!({"status": "success", "data": {"resultType": "scalar", "result": [1i64, "42.5"]}}),
        )
        .await
        .expect("scalar");
        assert_eq!((scalar.len(), scalar[0].value), (1, 42.5));
        let infinite = answer(
            StatusCode::OK,
            serde_json::json!({"status": "success", "data": {"resultType": "vector", "result": [
                {"metric": {}, "value": [1i64, "+Inf"]}
            ]}}),
        )
        .await
        .expect("vector");
        assert!(infinite[0].value.is_infinite());
    }

    #[tokio::test]
    async fn a_rejected_query_carries_the_reason() {
        let error = answer(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"status": "error", "errorType": "bad_data", "error": "unexpected end of input"}),
        )
        .await
        .expect_err("400");
        assert!(
            error.to_string().contains("unexpected end of input"),
            "{error}"
        );
        assert_eq!(error.kind(), crate::ErrorKind::Permanent);
        let bare = answer(StatusCode::NOT_FOUND, serde_json::json!({}))
            .await
            .expect_err("404");
        assert!(bare.to_string().contains("HTTP 404"), "{bare}");
    }

    #[tokio::test]
    async fn errors_are_classified() {
        let client = Client::new("http://example", Duration::from_secs(1)).expect("client");
        let error = client.query("  ", 1).await.expect_err("empty query");
        assert_eq!(error.kind(), crate::ErrorKind::Permanent);

        let app = Router::new().route(
            "/api/v1/query",
            get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        );
        let base = serve(app).await;
        let error = Client::new(base, Duration::from_secs(1))
            .expect("client")
            .query("up", 1)
            .await
            .expect_err("HTTP 500");
        assert_eq!(error.kind(), crate::ErrorKind::Transient);

        let app = Router::new().route(
            "/api/v1/query",
            get(|| async {
                axum::Json(serde_json::json!({
                    "status": "error",
                    "errorType": "bad_data",
                    "error": "parse error"
                }))
            }),
        );
        let base = serve(app).await;
        let error = Client::new(base, Duration::from_secs(1))
            .expect("client")
            .query("up", 1)
            .await
            .expect_err("API error");
        assert_eq!(error.kind(), crate::ErrorKind::Permanent);
    }
}
