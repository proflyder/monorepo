use std::sync::Arc;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use serde_json::{Value, json};

use crate::currency::{CurrencyError, Quote, Snapshot};
use crate::tools::{
    Annotations, BoxFuture, Deps, ToolGroup, ToolOutcome, ToolSpec, failure, respond,
};

pub const BUY_LABEL: &str = "покупка";
pub const SELL_LABEL: &str = "продажа";
pub const MAX_RANGE_DAYS: i64 = 35;

const LATEST_DESCRIPTION: &str = "Текущий курс доллара (USD/KZT) и рубля (RUB/KZT) с kurs.kz: покупка и продажа в тенге и время снимка. Вызывай на любой вопрос о курсе валют, например «какой курс доллара». Отвечай по полю speech.";
const HISTORY_DESCRIPTION: &str = "Сводка курсов USD/KZT и RUB/KZT за период: минимум, максимум, среднее и изменение. period: hour, day, week или month (по умолчанию day); либо from и to в RFC3339 с офсетом, не длиннее 35 дней.";
const MESSAGE_DESCRIPTION: &str = "Сводка курсов в формате канала курсов: свежие курсы kurs.kz и сработавшие пороги, HTML в details.html ровно как в канале. Ничего не отправляет. Для команды /rates; на вопросы голосом используй currency_latest.";
const MESSAGE_SPEECH: &str = "Сводка курсов kurs.kz готова.";
const CHECK_DESCRIPTION: &str = "Проверить курсы прямо сейчас: сервис курсов заново читает kurs.kz и отправляет свежие курсы и сработавшие пороги в канал курсов в Telegram. Только по явной просьбе владельца.";

pub struct CurrencyGroup {
    deps: Arc<Deps>,
}

impl CurrencyGroup {
    #[must_use]
    pub fn new(deps: Arc<Deps>) -> Self {
        Self { deps }
    }
}

impl ToolGroup for CurrencyGroup {
    fn name(&self) -> &'static str {
        "currency"
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "currency_latest",
                description: LATEST_DESCRIPTION,
                input_schema: json!({"type": "object", "additionalProperties": false, "properties": {}}),
                annotations: Annotations::read_only(),
            },
            ToolSpec {
                name: "currency_message",
                description: MESSAGE_DESCRIPTION,
                input_schema: json!({"type": "object", "additionalProperties": false, "properties": {}}),
                annotations: Annotations::read_only(),
            },
            ToolSpec {
                name: "currency_history",
                description: HISTORY_DESCRIPTION,
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "period": {"type": "string", "enum": ["hour", "day", "week", "month"]},
                        "from": {"type": "string", "description": "Начало, RFC3339 с офсетом."},
                        "to": {"type": "string", "description": "Конец, RFC3339 с офсетом."}
                    },
                }),
                annotations: Annotations::read_only(),
            },
            ToolSpec {
                name: "currency_check",
                description: CHECK_DESCRIPTION,
                input_schema: json!({"type": "object", "additionalProperties": false, "properties": {}}),
                annotations: Annotations {
                    read_only: false,
                    destructive: Some(false),
                    open_world: Some(false),
                },
            },
        ]
    }

    fn call<'a>(
        &'a self,
        name: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<ToolOutcome, String>> {
        Box::pin(async move {
            match name {
                "currency_latest" => Ok(latest(&self.deps).await),
                "currency_message" => Ok(message(&self.deps).await),
                "currency_history" => Ok(history(&self.deps, &arguments).await),
                "currency_check" => Ok(check(&self.deps).await),
                other => Err(format!("unknown tool {other:?}")),
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Labeled {
    pub buy: f64,
    pub sell: f64,
}

impl From<Quote> for Labeled {
    fn from(quote: Quote) -> Self {
        Self {
            buy: quote.sell,
            sell: quote.buy,
        }
    }
}

#[must_use]
pub fn fmt2(value: f64) -> String {
    format!("{value:.2}")
}

fn local(at: Timestamp, zone: &TimeZone) -> String {
    at.to_zoned(zone.clone())
        .strftime("%d.%m %H:%M")
        .to_string()
}

fn unavailable_text(error: &CurrencyError) -> &'static str {
    match error {
        CurrencyError::Empty => "Курсов пока нет: сервис курсов ещё ничего не сохранил.",
        CurrencyError::Unavailable(_) => "Сервис курсов сейчас недоступен.",
    }
}

#[must_use]
pub fn latest_display(snapshot: &Snapshot, zone: &TimeZone) -> String {
    let usd = Labeled::from(snapshot.rates.usd);
    let rub = Labeled::from(snapshot.rates.rub);
    format!(
        "**Курсы kurs.kz** · {}\n**USD/KZT** {BUY_LABEL} {} · {SELL_LABEL} {}\n**RUB/KZT** {BUY_LABEL} {} · {SELL_LABEL} {}",
        local(snapshot.timestamp, zone),
        fmt2(usd.buy),
        fmt2(usd.sell),
        fmt2(rub.buy),
        fmt2(rub.sell),
    )
}

#[must_use]
pub fn latest_speech(snapshot: &Snapshot) -> String {
    let usd = Labeled::from(snapshot.rates.usd);
    let rub = Labeled::from(snapshot.rates.rub);
    format!(
        "Доллар: {BUY_LABEL} {}, {SELL_LABEL} {} тенге. Рубль: {BUY_LABEL} {}, {SELL_LABEL} {}.",
        fmt2(usd.buy),
        fmt2(usd.sell),
        fmt2(rub.buy),
        fmt2(rub.sell),
    )
}

async fn latest(deps: &Deps) -> ToolOutcome {
    let Some(api) = deps.currency() else {
        return failure("Сервис курсов не настроен.", None::<Value>);
    };
    match api.latest().await {
        Ok(snapshot) => respond(
            latest_speech(&snapshot),
            Some(json!({
                "display": latest_display(&snapshot, &deps.location),
                "timestamp": snapshot.timestamp.to_string(),
                "source": "kurs.kz",
                "usd_kzt": Labeled::from(snapshot.rates.usd),
                "rub_kzt": Labeled::from(snapshot.rates.rub),
                "labels": "buy = цена покупки валюты владельцем (лучшая из дешёвых котировок), sell = цена продажи",
            })),
        ),
        Err(error) => failure(
            unavailable_text(&error),
            Some(json!({"error": error.to_string()})),
        ),
    }
}

async fn message(deps: &Deps) -> ToolOutcome {
    let Some(api) = deps.currency() else {
        return failure("Сервис курсов не настроен.", None::<Value>);
    };
    match api.render().await {
        Ok(html) => respond(
            MESSAGE_SPEECH,
            Some(json!({"html": html, "source": "kurs.kz"})),
        ),
        Err(error) => failure(
            unavailable_text(&error),
            Some(json!({"error": error.to_string()})),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Summary {
    pub min: f64,
    pub max: f64,
    pub avg: f64,
    pub first: f64,
    pub last: f64,
    pub change_percent: f64,
}

#[must_use]
pub fn summarize(values: &[f64]) -> Option<Summary> {
    let values: Vec<f64> = values
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect();
    let first = *values.first()?;
    let last = *values.last()?;
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    #[allow(clippy::cast_precision_loss)]
    let avg = values.iter().sum::<f64>() / values.len() as f64;
    Some(Summary {
        min,
        max,
        avg,
        first,
        last,
        change_percent: (last - first) / first * 100.0,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Hour,
    Day,
    Week,
    Month,
}

impl Period {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "hour" | "час" => Some(Self::Hour),
            "" | "day" | "день" | "сутки" => Some(Self::Day),
            "week" | "неделя" => Some(Self::Week),
            "month" | "месяц" => Some(Self::Month),
            _ => None,
        }
    }

    const fn hours(self) -> i64 {
        match self {
            Self::Hour => 1,
            Self::Day => 24,
            Self::Week => 168,
            Self::Month => 720,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Hour => "за час",
            Self::Day => "за день",
            Self::Week => "за неделю",
            Self::Month => "за месяц",
        }
    }
}

fn range(
    arguments: &Value,
    now: Timestamp,
) -> Result<(Timestamp, Timestamp, String), &'static str> {
    let text = |key: &str| {
        arguments[key]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    match (text("from"), text("to")) {
        (Some(from), Some(to)) => {
            let from: Timestamp = from.parse().map_err(|_| "from: нужен RFC3339 с офсетом")?;
            let to: Timestamp = to.parse().map_err(|_| "to: нужен RFC3339 с офсетом")?;
            if to <= from {
                return Err("to должен быть позже from");
            }
            if to.duration_since(from) > SignedDuration::from_hours(MAX_RANGE_DAYS * 24) {
                return Err("диапазон не длиннее 35 дней");
            }
            Ok((from, to, "за выбранный период".to_owned()))
        }
        (None, None) => {
            let period = Period::parse(text("period").unwrap_or_default())
                .ok_or("period: hour, day, week или month")?;
            let from = now
                .checked_sub(SignedDuration::from_hours(period.hours()))
                .map_err(|_| "period")?;
            Ok((from, now, period.label().to_owned()))
        }
        _ => Err("from и to задаются вместе"),
    }
}

fn arrow(change: f64) -> &'static str {
    if change > 0.0 {
        "выше"
    } else if change < 0.0 {
        "ниже"
    } else {
        "без изменений"
    }
}

fn summary_line(pair: &str, label: &str, summary: &Summary) -> String {
    format!(
        "**{pair}** {label}: {} → {} ({} на {}%), мин {} · макс {} · сред {}",
        fmt2(summary.first),
        fmt2(summary.last),
        arrow(summary.change_percent),
        fmt2(summary.change_percent.abs()),
        fmt2(summary.min),
        fmt2(summary.max),
        fmt2(summary.avg),
    )
}

#[must_use]
pub fn history_report(records: &[Snapshot], label: &str) -> Option<(String, String, Value)> {
    let mut ordered = records.to_vec();
    ordered.sort_by_key(|record| record.timestamp);
    let series = |pick: fn(&Snapshot) -> f64| ordered.iter().map(pick).collect::<Vec<_>>();
    let usd_buy = summarize(&series(|record| record.rates.usd.sell))?;
    let usd_sell = summarize(&series(|record| record.rates.usd.buy))?;
    let rub_buy = summarize(&series(|record| record.rates.rub.sell))?;
    let rub_sell = summarize(&series(|record| record.rates.rub.buy))?;
    let display = [
        format!("**Курсы kurs.kz** {label}, снимков: {}", ordered.len()),
        summary_line("USD/KZT", BUY_LABEL, &usd_buy),
        summary_line("USD/KZT", SELL_LABEL, &usd_sell),
        summary_line("RUB/KZT", BUY_LABEL, &rub_buy),
        summary_line("RUB/KZT", SELL_LABEL, &rub_sell),
    ]
    .join("\n");
    let speech = format!(
        "Доллар {label}: {BUY_LABEL} {} тенге, {} на {}%. Рубль: {BUY_LABEL} {}, {} на {}%.",
        fmt2(usd_buy.last),
        arrow(usd_buy.change_percent),
        fmt2(usd_buy.change_percent.abs()),
        fmt2(rub_buy.last),
        arrow(rub_buy.change_percent),
        fmt2(rub_buy.change_percent.abs()),
    );
    let details = json!({
        "display": display,
        "records": ordered.len(),
        "usd_kzt": {"buy": usd_buy, "sell": usd_sell},
        "rub_kzt": {"buy": rub_buy, "sell": rub_sell},
    });
    Some((speech, display, details))
}

async fn history(deps: &Deps, arguments: &Value) -> ToolOutcome {
    let Some(api) = deps.currency() else {
        return failure("Сервис курсов не настроен.", None::<Value>);
    };
    let (from, to, label) = match range(arguments, deps.now()) {
        Ok(range) => range,
        Err(reason) => return failure(format!("Неверный период: {reason}."), None::<Value>),
    };
    match api.history(from, to).await {
        Ok(records) => match history_report(&records, &label) {
            Some((speech, _, details)) => respond(speech, Some(details)),
            None => respond(
                format!("Нет сохранённых курсов {label}."),
                Some(json!({"display": format!("Нет сохранённых курсов {label}."), "records": 0})),
            ),
        },
        Err(error) => failure(
            unavailable_text(&error),
            Some(json!({"error": error.to_string()})),
        ),
    }
}

async fn check(deps: &Deps) -> ToolOutcome {
    let Some(api) = deps.currency() else {
        return failure("Сервис курсов не настроен.", None::<Value>);
    };
    deps.audit("currency_check", "currency", "started");
    match api.check().await {
        Ok(html) => {
            deps.audit("currency_check", "currency", "ok");
            let text = "Курсы проверены, свежая сводка отправлена в канал курсов.";
            let details = html.map_or_else(
                || json!({"display": text}),
                |html| json!({"display": text, "html": html}),
            );
            respond(text, Some(details))
        }
        Err(error) => {
            deps.audit("currency_check", "currency", "failed");
            failure(
                "Не удалось проверить курсы: сервис курсов недоступен.",
                Some(json!({"error": error.to_string()})),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use axum::Router;
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};

    use super::*;
    use crate::currency::Client;
    use crate::domain::clock::Clock;
    use crate::domain::state::{AgentMode, KeyedStore, PendingStore};
    use crate::metrics::Metrics;

    const TOKEN: &str = "api-token";
    const CHANNEL_HTML: &str = "💱 <b>Курсы валют на kurs.kz</b>\n\n🇺🇸 <b>USD → KZT</b>\n💵 Покупка: <code>487.20</code> ₸\n💸 Продажа: <code>485.50</code> ₸\n";

    struct FixedClock;

    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            "2026-12-01T12:00:00Z".parse().expect("now")
        }
    }

    #[derive(Default)]
    struct Fake {
        empty: bool,
        calls: Mutex<Vec<String>>,
    }

    type Shared = Arc<Fake>;

    fn authorized(headers: &HeaderMap) -> bool {
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            == Some("Bearer api-token")
    }

    fn record(at: &str, usd_buy: f64, usd_sell: f64) -> Value {
        json!({"timestamp": at, "rates": {"usdToKzt": {"buy": usd_buy, "sell": usd_sell}, "rubToKzt": {"buy": 6.21, "sell": 6.35}}})
    }

    async fn latest_route(
        State(fake): State<Shared>,
        headers: HeaderMap,
    ) -> axum::response::Response {
        fake.calls.lock().expect("calls").push("latest".to_owned());
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if fake.empty {
            return StatusCode::NOT_FOUND.into_response();
        }
        axum::Json(record("2026-12-01T11:00:00Z", 516.10, 518.55)).into_response()
    }

    async fn history_route(
        State(fake): State<Shared>,
        headers: HeaderMap,
        Query(query): Query<std::collections::BTreeMap<String, String>>,
    ) -> axum::response::Response {
        fake.calls.lock().expect("calls").push(format!(
            "history:{}:{}",
            query.get("from").cloned().unwrap_or_default(),
            query.get("to").cloned().unwrap_or_default()
        ));
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!({"records": [
            record("2026-12-01T11:00:00Z", 516.0, 520.0),
            record("2026-11-30T13:00:00Z", 510.0, 500.0),
            record("2026-12-01T00:00:00Z", 512.0, 510.0),
        ], "totalCount": 3}))
        .into_response()
    }

    async fn trigger_route(
        State(fake): State<Shared>,
        headers: HeaderMap,
    ) -> axum::response::Response {
        fake.calls.lock().expect("calls").push("trigger".to_owned());
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!({"message": "ok", "executionTimeMs": 1, "html": CHANNEL_HTML}))
            .into_response()
    }

    async fn render_route(
        State(fake): State<Shared>,
        headers: HeaderMap,
    ) -> axum::response::Response {
        fake.calls.lock().expect("calls").push("render".to_owned());
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!({"html": CHANNEL_HTML})).into_response()
    }

    async fn serve(fake: Shared) -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/api/latest", get(latest_route))
            .route("/api/history", get(history_route))
            .route("/api/trigger", post(trigger_route))
            .route("/api/render", get(render_route))
            .with_state(fake);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{address}"), handle)
    }

    fn deps(currency: Option<Arc<dyn crate::currency::CurrencyApi>>) -> Arc<Deps> {
        Arc::new(Deps {
            catalog: None,
            prom: None,
            alerts: None,
            loki: None,
            kube: None,
            report: None,
            checks: None,
            pending: Arc::new(PendingStore::new(
                Duration::from_secs(90),
                Arc::new(FixedClock),
            )),
            timers: Arc::new(crate::tools::TimerScheduler),
            metrics: Arc::new(Metrics::new()),
            clock: Arc::new(FixedClock),
            location: TimeZone::get("Asia/Almaty").expect("zone"),
            timezone_name: "Asia/Almaty".to_owned(),
            scheduler: None,
            push: None,
            cooldown: Duration::from_secs(60),
            self_restart_delay: Duration::from_secs(1),
            query_timeout: Duration::from_secs(5),
            status_timeout: Duration::from_secs(1),
            report_timeout: Duration::from_secs(1),
            log_byte_cap: Arc::new(std::sync::atomic::AtomicUsize::new(1024)),
            bb: None,
            bb_targets: None,
            bb_pending: Arc::new(KeyedStore::new(
                Duration::from_secs(90),
                Arc::new(FixedClock),
            )),
            bb_mode: Arc::new(AgentMode::new()),
            assistant_work: None,
            currency,
        })
    }

    async fn start_group(
        fake: &Shared,
        token: &str,
    ) -> (CurrencyGroup, tokio::task::JoinHandle<()>) {
        let (url, handle) = serve(Arc::clone(fake)).await;
        let client = Client::new(&url, token.to_owned(), Duration::from_secs(5)).expect("client");
        (CurrencyGroup::new(deps(Some(Arc::new(client)))), handle)
    }

    fn display(outcome: &ToolOutcome) -> String {
        outcome.structured()["details"]["display"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    #[tokio::test]
    async fn latest_labels_the_cheapest_quote_as_buying_and_speaks_without_markup() {
        let fake = Shared::default();
        let (group, server) = start_group(&fake, TOKEN).await;
        let outcome = group
            .call("currency_latest", json!({}))
            .await
            .expect("call");
        server.abort();
        assert_eq!(
            outcome.speech,
            "Доллар: покупка 518.55, продажа 516.10 тенге. Рубль: покупка 6.35, продажа 6.21."
        );
        assert!(!outcome.speech.contains('*'));
        assert_eq!(
            display(&outcome),
            "**Курсы kurs.kz** · 01.12 16:00\n**USD/KZT** покупка 518.55 · продажа 516.10\n**RUB/KZT** покупка 6.35 · продажа 6.21"
        );
    }

    #[tokio::test]
    async fn history_summarizes_the_period_in_time_order() {
        let fake = Shared::default();
        let (group, server) = start_group(&fake, TOKEN).await;
        let outcome = group
            .call("currency_history", json!({"period": "day"}))
            .await
            .expect("call");
        server.abort();
        assert_eq!(
            fake.calls.lock().expect("calls").as_slice(),
            ["history:2026-11-30T12:00:00Z:2026-12-01T12:00:00Z"]
        );
        let shown = display(&outcome);
        assert!(
            shown.contains("**USD/KZT** покупка: 500.00 → 520.00 (выше на 4.00%), мин 500.00 · макс 520.00 · сред 510.00"),
            "{shown}"
        );
        assert!(
            outcome
                .speech
                .starts_with("Доллар за день: покупка 520.00 тенге, выше на 4.00%")
        );
    }

    #[tokio::test]
    async fn history_rejects_bad_ranges_without_calling_the_service() {
        let fake = Shared::default();
        let (group, server) = start_group(&fake, TOKEN).await;
        for arguments in [
            json!({"period": "year"}),
            json!({"from": "2026-11-01T00:00:00Z"}),
            json!({"from": "2026-10-01T00:00:00Z", "to": "2026-12-01T00:00:00Z"}),
        ] {
            let outcome = group
                .call("currency_history", arguments)
                .await
                .expect("call");
            assert!(
                outcome.speech.starts_with("Неверный период"),
                "{}",
                outcome.speech
            );
        }
        server.abort();
        assert!(fake.calls.lock().expect("calls").is_empty());
    }

    #[tokio::test]
    async fn check_runs_the_pipeline_once() {
        let fake = Shared::default();
        let (group, server) = start_group(&fake, TOKEN).await;
        let outcome = group.call("currency_check", json!({})).await.expect("call");
        server.abort();
        assert_eq!(fake.calls.lock().expect("calls").as_slice(), ["trigger"]);
        assert!(outcome.speech.starts_with("Курсы проверены"));
        assert_eq!(outcome.structured()["details"]["html"], CHANNEL_HTML);
    }

    #[tokio::test]
    async fn message_returns_the_channel_html_verbatim_without_sending() {
        let fake = Shared::default();
        let (group, server) = start_group(&fake, TOKEN).await;
        let outcome = group
            .call("currency_message", json!({}))
            .await
            .expect("call");
        server.abort();
        assert_eq!(fake.calls.lock().expect("calls").as_slice(), ["render"]);
        assert_eq!(outcome.structured()["details"]["html"], CHANNEL_HTML);
        assert!(!outcome.speech.contains('<'));
    }

    #[tokio::test]
    async fn failures_are_short_speech() {
        let fake = Arc::new(Fake {
            empty: true,
            ..Fake::default()
        });
        let (group, server) = start_group(&fake, TOKEN).await;
        let empty = group
            .call("currency_latest", json!({}))
            .await
            .expect("call");
        assert!(empty.speech.starts_with("Курсов пока нет"));
        let (denied, other) = start_group(&fake, "wrong").await;
        let outcome = denied
            .call("currency_check", json!({}))
            .await
            .expect("call");
        server.abort();
        other.abort();
        assert_eq!(
            outcome.speech,
            "Не удалось проверить курсы: сервис курсов недоступен."
        );
        let missing = CurrencyGroup::new(deps(None));
        let outcome = missing
            .call("currency_latest", json!({}))
            .await
            .expect("call");
        assert_eq!(outcome.speech, "Сервис курсов не настроен.");
    }

    #[test]
    fn summaries_skip_broken_values() {
        let summary = summarize(&[0.0, 10.0, f64::NAN, 12.0, f64::INFINITY]).expect("summary");
        assert!((summary.change_percent - 20.0).abs() < 1e-9);
        assert!((summary.avg - 11.0).abs() < 1e-9);
        assert_eq!(summarize(&[0.0]), None);
    }
}
