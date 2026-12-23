use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::domain::alerts;
use crate::domain::clock::Clock;
use crate::domain::message;
use crate::domain::model::{PERIODS, Period, Rates, Record, SentAlert};
use crate::metrics::Metrics;
use crate::store::{Store, StoreError};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait RatesSource: Send + Sync {
    fn fetch(&self) -> BoxFuture<'_, Result<Rates, String>>;
}

pub trait MessageSender: Send + Sync {
    fn send<'a>(&'a self, chat_id: &'a str, text: &'a str) -> BoxFuture<'a, Result<(), SendError>>;
}

const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];
const BASELINE_TOLERANCE_SECONDS: i64 = 5 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendError {
    pub message: String,
    pub is_transient: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Hourly,
    Manual,
}

impl Run {
    #[must_use]
    pub const fn job(self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Manual => "trigger",
        }
    }

    const fn retry_delays(self) -> &'static [Duration] {
        match self {
            Self::Hourly => &RETRY_DELAYS,
            Self::Manual => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineError(pub String);

impl fmt::Display for PipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PipelineError {}

pub struct Pipeline {
    pub source: Arc<dyn RatesSource>,
    pub store: Arc<Store>,
    pub sender: Arc<dyn MessageSender>,
    pub metrics: Arc<Metrics>,
    pub clock: Arc<dyn Clock>,
    pub stop: CancellationToken,
}

impl fmt::Debug for Pipeline {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pipeline")
            .field(
                "clock",
                &crate::domain::clock::debug_clock(self.clock.as_ref()),
            )
            .finish_non_exhaustive()
    }
}

impl Pipeline {
    async fn fetch(&self, job: &str, retry_delays: &[Duration]) -> Result<Rates, PipelineError> {
        self.metrics.inc_job_run(job);
        let mut delays = retry_delays.iter();
        loop {
            let started = Instant::now();
            let fetched = self.source.fetch().await;
            self.metrics
                .observe_parse(job, started.elapsed().as_secs_f64());
            let cause = match fetched {
                Ok(rates) => return Ok(rates),
                Err(cause) => cause,
            };
            if let Some(delay) = delays.next() {
                tracing::warn!(job, error = %cause, "currency rates not fetched, trying again");
                if self.pause(*delay).await {
                    continue;
                }
            }
            self.metrics.inc_job_failure(job);
            tracing::error!(job, error = %cause, "failed to fetch currency rates");
            return Err(PipelineError(cause));
        }
    }

    async fn send(
        &self,
        chat_id: &str,
        text: &str,
        retry_delays: &[Duration],
    ) -> Result<(), PipelineError> {
        let mut delays = retry_delays.iter();
        loop {
            let error = match self.sender.send(chat_id, text).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if error.is_transient
                && let Some(delay) = delays.next()
            {
                tracing::warn!(
                    chat_id,
                    error = error.message,
                    "message not sent, trying again"
                );
                if self.pause(*delay).await {
                    continue;
                }
            }
            self.metrics.inc_telegram_failure();
            tracing::error!(
                chat_id,
                error = error.message,
                "failed to send message to telegram"
            );
            return Err(PipelineError(error.message));
        }
    }

    async fn pause(&self, delay: Duration) -> bool {
        tokio::select! {
            () = self.stop.cancelled() => false,
            () = tokio::time::sleep(delay) => true,
        }
    }

    async fn plan(&self, rates: &Rates, skip_dedup: bool, now: jiff::Timestamp) -> alerts::Plan {
        let mut baselines = HashMap::new();
        for period in PERIODS {
            match self
                .store
                .record_before(baseline_cutoff(now, &period))
                .await
            {
                Ok(record) => {
                    baselines.insert(period.name, record);
                }
                Err(StoreError::NotFound) => {}
                Err(error) => {
                    tracing::error!(%error, period = period.name, "failed to get historical data");
                }
            }
        }
        let sent = if skip_dedup {
            HashMap::new()
        } else {
            self.store.sent_alerts().await.unwrap_or_else(|error| {
                tracing::error!(%error, "failed to read sent alerts");
                HashMap::new()
            })
        };
        alerts::plan(
            rates,
            skip_dedup,
            |period| baselines.get(period.name).copied(),
            |key| sent.get(key).cloned(),
        )
    }

    pub async fn render(&self) -> Result<String, PipelineError> {
        let rates = self.fetch("render", &[]).await?;
        let plan = self.plan(&rates, true, self.clock.now()).await;
        Ok(message::format(&rates, &plan.alerts))
    }

    pub async fn run(&self, run: Run, chat_id: &str) -> Result<Option<String>, PipelineError> {
        let job = run.job();
        let is_manual = run == Run::Manual;
        let rates = self.fetch(job, run.retry_delays()).await?;
        let now = self.clock.now();

        self.metrics.set_rates(
            rates.usd_to_kzt.buy,
            rates.usd_to_kzt.sell,
            rates.rub_to_kzt.buy,
            rates.rub_to_kzt.sell,
        );
        log_rate("USD", "KZT", rates.usd_to_kzt, now);
        log_rate("RUB", "KZT", rates.rub_to_kzt, now);

        if is_manual {
            tracing::info!("skipping history save (manual trigger)");
        } else {
            let record = Record {
                timestamp: now,
                rates,
            };
            if let Err(error) = self.store.save_record(&record).await {
                tracing::error!(%error, "failed to save history");
            }
        }

        let plan = self.plan(&rates, is_manual, now).await;

        for key in &plan.clears {
            if let Err(error) = self.store.clear_sent_alert(key).await {
                tracing::error!(%error, "failed to clear sent alert");
            }
        }

        if plan.alerts.is_empty() && !is_manual {
            tracing::info!("no thresholds exceeded, skipping telegram notification");
            return Ok(None);
        }

        let text = message::format(&rates, &plan.alerts);
        tracing::debug!(text, "message content");
        self.send(chat_id, &text, run.retry_delays())
            .await
            .inspect_err(|_| self.metrics.inc_job_failure(job))?;
        for alert in &plan.alerts {
            let record = SentAlert {
                key: alert.key(),
                level: alert.level,
                direction: alert.direction,
                rate_at_alert: alert.new_rate,
                change_percent: alert.change_percent,
            };
            if let Err(error) = self.store.record_sent_alert(&record).await {
                tracing::error!(%error, pair = alert.pair.as_str(), "failed to record sent alert");
            }
        }
        Ok(Some(text))
    }
}

fn baseline_cutoff(now: jiff::Timestamp, period: &Period) -> jiff::Timestamp {
    let age = period.seconds - BASELINE_TOLERANCE_SECONDS;
    jiff::Timestamp::from_second(now.as_second().saturating_sub(age))
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

fn log_rate(from: &str, to: &str, rate: crate::domain::model::ExchangeRate, now: jiff::Timestamp) {
    tracing::info!(
        event = "currency_rate_updated",
        currency_from = from,
        currency_to = to,
        rate_buy = rate.buy,
        rate_sell = rate.sell,
        timestamp = now.as_millisecond(),
        "currency rate updated"
    );
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::domain::clock::FixedClock;
    use crate::domain::model::ExchangeRate;

    struct Source {
        result: Result<Rates, String>,
        failures: AtomicUsize,
        calls: AtomicUsize,
    }

    impl RatesSource for Source {
        fn fetch(&self) -> BoxFuture<'_, Result<Rates, String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let is_failing = take_one(&self.failures);
            Box::pin(async move {
                if is_failing {
                    return Err("timeout".to_owned());
                }
                self.result.clone()
            })
        }
    }

    struct Sender {
        sent: std::sync::Mutex<Vec<(String, String)>>,
        failures: AtomicUsize,
        is_transient: bool,
        calls: AtomicUsize,
    }

    fn take_one(left: &AtomicUsize) -> bool {
        left.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
            left.checked_sub(1)
        })
        .is_ok()
    }

    impl MessageSender for Sender {
        fn send<'a>(
            &'a self,
            chat_id: &'a str,
            text: &'a str,
        ) -> BoxFuture<'a, Result<(), SendError>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if take_one(&self.failures) {
                    return Err(SendError {
                        message: "telegram down".to_owned(),
                        is_transient: self.is_transient,
                    });
                }
                self.sent
                    .lock()
                    .expect("lock")
                    .push((chat_id.to_owned(), text.to_owned()));
                Ok(())
            })
        }
    }

    fn rates() -> Rates {
        Rates {
            usd_to_kzt: ExchangeRate {
                buy: 500.0,
                sell: 501.0,
            },
            rub_to_kzt: ExchangeRate {
                buy: 5.0,
                sell: 5.1,
            },
        }
    }

    fn pipeline(source: Result<Rates, String>, fail: bool) -> Pipeline {
        pipeline_with_sender(source, fail).0
    }

    fn pipeline_with_sender(source: Result<Rates, String>, fail: bool) -> (Pipeline, Arc<Sender>) {
        let now: jiff::Timestamp = "2026-10-31T12:00:00Z".parse().expect("now");
        let sender = Arc::new(Sender {
            sent: std::sync::Mutex::new(Vec::new()),
            failures: AtomicUsize::new(usize::from(fail)),
            is_transient: false,
            calls: AtomicUsize::new(0),
        });
        let pipeline = Pipeline {
            source: Arc::new(Source {
                result: source,
                failures: AtomicUsize::new(0),
                calls: AtomicUsize::new(0),
            }),
            store: Arc::new(Store::open_in_memory().expect("store")),
            sender: Arc::clone(&sender) as Arc<dyn MessageSender>,
            metrics: Arc::new(Metrics::new()),
            clock: Arc::new(FixedClock(now)),
            stop: CancellationToken::new(),
        };
        (pipeline, sender)
    }

    #[tokio::test]
    async fn a_manual_trigger_always_sends_and_does_not_save_history() {
        let pipeline = pipeline(Ok(rates()), false);
        pipeline.run(Run::Manual, "123").await.expect("run");
        assert_eq!(pipeline.store.count_records().await.expect("records"), 0);
    }

    #[tokio::test]
    async fn a_fetch_failure_is_returned_verbatim() {
        let pipeline = pipeline(Err("parse exploded".to_owned()), false);
        let error = pipeline.run(Run::Manual, "123").await.expect_err("fetch");
        assert_eq!(error.to_string(), "parse exploded");
    }

    #[tokio::test]
    async fn a_sender_failure_is_reported_and_no_alert_is_recorded() {
        let pipeline = pipeline(Ok(rates()), true);
        let error = pipeline.run(Run::Manual, "123").await.expect_err("send");
        assert_eq!(error.to_string(), "telegram down");
        assert_eq!(pipeline.store.count_sent_alerts().await.expect("sent"), 0);
    }

    #[tokio::test]
    async fn a_firing_alert_is_sent_and_recorded() {
        let pipeline = pipeline(Ok(rates()), false);
        pipeline
            .store
            .save_record(&Record {
                timestamp: "2026-10-31T11:00:00Z".parse().expect("time"),
                rates: Rates {
                    usd_to_kzt: ExchangeRate {
                        buy: 400.0,
                        sell: 400.0,
                    },
                    rub_to_kzt: ExchangeRate {
                        buy: 5.0,
                        sell: 5.1,
                    },
                },
            })
            .await
            .expect("seed");
        pipeline.run(Run::Hourly, "123").await.expect("run");
        let sent = pipeline.store.count_sent_alerts().await.expect("sent");
        assert!(sent > 0, "hourly alert should be recorded");
    }

    #[tokio::test]
    async fn the_rendered_text_is_exactly_what_the_channel_receives() {
        let (pipeline, sender) = pipeline_with_sender(Ok(rates()), false);
        pipeline
            .store
            .save_record(&Record {
                timestamp: "2026-10-01T11:00:00Z".parse().expect("time"),
                rates: Rates {
                    usd_to_kzt: ExchangeRate {
                        buy: 500.0,
                        sell: 501.0,
                    },
                    rub_to_kzt: ExchangeRate {
                        buy: 4.8,
                        sell: 4.85,
                    },
                },
            })
            .await
            .expect("seed");
        let rendered = pipeline.render().await.expect("render");
        let returned = pipeline
            .run(Run::Manual, "123")
            .await
            .expect("run")
            .expect("text");
        let sent = sent_texts(&sender);
        assert_eq!(sent, vec![rendered.clone()]);
        assert_eq!(returned, rendered);
        assert!(rendered.contains("━━━━━━━━"));
        assert!(pipeline.store.count_sent_alerts().await.expect("sent") > 0);
    }

    #[tokio::test]
    async fn rendering_sends_nothing_and_records_nothing() {
        let (pipeline, sender) = pipeline_with_sender(Ok(rates()), false);
        let rendered = pipeline.render().await.expect("render");
        assert!(rendered.starts_with("💱 <b>Курсы валют на kurs.kz</b>\n"));
        assert!(sent_texts(&sender).is_empty());
        assert_eq!(pipeline.store.count_records().await.expect("records"), 0);
        assert_eq!(pipeline.store.count_sent_alerts().await.expect("sent"), 0);
    }

    fn usd_rate(usd: f64) -> Rates {
        Rates {
            usd_to_kzt: ExchangeRate {
                buy: usd,
                sell: usd,
            },
            rub_to_kzt: ExchangeRate {
                buy: 5.0,
                sell: 5.1,
            },
        }
    }

    #[tokio::test]
    async fn the_hour_baseline_is_the_last_run_even_when_it_finished_later_in_its_minute() {
        let (pipeline, sender) = pipeline_with_sender(Ok(usd_rate(500.0)), false);
        for (time, usd) in [
            ("2026-10-31T10:00:01Z", 400.0),
            ("2026-10-31T11:00:01.4Z", 499.0),
        ] {
            pipeline
                .store
                .save_record(&Record {
                    timestamp: time.parse().expect("time"),
                    rates: usd_rate(usd),
                })
                .await
                .expect("seed");
        }
        pipeline.run(Run::Hourly, "123").await.expect("run");
        assert!(sent_texts(&sender).is_empty());
    }

    fn flaky(
        fetch: usize,
        send: usize,
        is_transient: bool,
    ) -> (Pipeline, Arc<Source>, Arc<Sender>) {
        let mut pipeline = pipeline(Ok(rates()), false);
        let source = Arc::new(Source {
            result: Ok(rates()),
            failures: AtomicUsize::new(fetch),
            calls: AtomicUsize::new(0),
        });
        let sender = Arc::new(Sender {
            sent: std::sync::Mutex::new(Vec::new()),
            failures: AtomicUsize::new(send),
            is_transient,
            calls: AtomicUsize::new(0),
        });
        pipeline.source = Arc::clone(&source) as Arc<dyn RatesSource>;
        pipeline.sender = Arc::clone(&sender) as Arc<dyn MessageSender>;
        (pipeline, source, sender)
    }

    async fn seed_old_rate(pipeline: &Pipeline) {
        pipeline
            .store
            .save_record(&Record {
                timestamp: "2026-10-31T11:00:00Z".parse().expect("time"),
                rates: usd_rate(400.0),
            })
            .await
            .expect("seed");
    }

    #[tokio::test(start_paused = true)]
    async fn the_hourly_run_retries_a_failed_fetch_and_a_transient_send_error() {
        let (pipeline, source, sender) = flaky(2, 2, true);
        seed_old_rate(&pipeline).await;
        pipeline.run(Run::Hourly, "123").await.expect("run");
        assert_eq!(source.calls.load(Ordering::SeqCst), 3);
        assert_eq!(sender.calls.load(Ordering::SeqCst), 3);
        assert_eq!(sent_texts(&sender).len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_permanent_send_error_and_a_manual_run_are_not_retried() {
        let (pipeline, _, sender) = flaky(0, 1, false);
        seed_old_rate(&pipeline).await;
        pipeline.run(Run::Hourly, "123").await.expect_err("send");
        assert_eq!(sender.calls.load(Ordering::SeqCst), 1);
        let (pipeline, source, _) = flaky(1, 0, true);
        pipeline.run(Run::Manual, "123").await.expect_err("fetch");
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stopping_the_service_ends_the_wait_for_a_retry() {
        let (pipeline, source, _) = flaky(3, 0, true);
        pipeline.stop.cancel();
        pipeline.run(Run::Hourly, "123").await.expect_err("fetch");
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }

    fn sent_texts(sender: &Sender) -> Vec<String> {
        sender
            .sent
            .lock()
            .expect("lock")
            .iter()
            .map(|(_, text)| text.clone())
            .collect()
    }
}
