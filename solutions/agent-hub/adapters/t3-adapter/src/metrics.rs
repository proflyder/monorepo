use std::sync::Arc;

use prometheus_client::encoding::text::encode;
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::Family;
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::registry::Registry;

type Labels<const N: usize> = [(&'static str, &'static str); N];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
}

impl Outcome {
    pub const fn of<T, E>(result: &Result<T, E>) -> Self {
        if result.is_ok() {
            Self::Done
        } else {
            Self::Failed
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Metrics {
    registry: Arc<Registry>,
    sign_ins: Family<Labels<1>, Counter>,
    token_expires: Gauge,
    streams: Family<Labels<2>, Counter>,
    unreadable: Counter,
    checks: Family<Labels<1>, Counter>,
    signals: Family<Labels<1>, Counter>,
    guard_connected: Gauge,
    task_calls: Family<Labels<2>, Counter>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl Metrics {
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Registry::with_prefix("t3_adapter");
        let sign_ins = Family::<Labels<1>, Counter>::default();
        let token_expires = Gauge::default();
        let streams = Family::<Labels<2>, Counter>::default();
        let unreadable = Counter::default();
        let checks = Family::<Labels<1>, Counter>::default();
        let signals = Family::<Labels<1>, Counter>::default();
        let guard_connected = Gauge::default();
        let task_calls = Family::<Labels<2>, Counter>::default();
        registry.register("sign_ins", "Sign-ins to T3 Code", sign_ins.clone());
        registry.register(
            "token_expires_timestamp_seconds",
            "When the current token expires, 0 without a token",
            token_expires.clone(),
        );
        registry.register(
            "event_streams",
            "Attempts to open an event stream",
            streams.clone(),
        );
        registry.register(
            "unreadable_events",
            "Events this version does not understand",
            unreadable.clone(),
        );
        registry.register(
            "thread_checks",
            "Comparisons with the thread list",
            checks.clone(),
        );
        registry.register("signals", "Signals by their fate", signals.clone());
        registry.register(
            "guard_connected",
            "Whether the guard is connected",
            guard_connected.clone(),
        );
        registry.register("task_calls", "Task calls by answer", task_calls.clone());
        Self {
            registry: Arc::new(registry),
            sign_ins,
            token_expires,
            streams,
            unreadable,
            checks,
            signals,
            guard_connected,
            task_calls,
        }
    }

    pub fn sign_in(&self, outcome: Outcome) {
        self.sign_ins
            .get_or_create(&[("outcome", outcome.as_str())])
            .inc();
    }

    pub fn token_expires(&self, unix_seconds: i64) {
        self.token_expires.set(unix_seconds);
    }

    pub fn stream(&self, topic: &'static str, outcome: Outcome) {
        self.streams
            .get_or_create(&[("topic", topic), ("outcome", outcome.as_str())])
            .inc();
    }

    pub fn unreadable_event(&self) {
        self.unreadable.inc();
    }

    pub fn thread_check(&self, outcome: Outcome) {
        self.checks
            .get_or_create(&[("outcome", outcome.as_str())])
            .inc();
    }

    pub fn signals_queued(&self, count: u64) {
        self.signals
            .get_or_create(&[("fate", "queued")])
            .inc_by(count);
    }

    pub fn short_turn(&self) {
        self.signals.get_or_create(&[("fate", "short_turn")]).inc();
    }

    pub fn signals_dropped(&self, count: u64) {
        self.signals
            .get_or_create(&[("fate", "dropped")])
            .inc_by(count);
    }

    pub fn signal_delivered(&self) {
        self.signals.get_or_create(&[("fate", "delivered")]).inc();
    }

    pub fn guard_connected(&self, connected: bool) {
        self.guard_connected.set(i64::from(connected));
    }

    pub fn task_call(&self, verb: &'static str, answer: &'static str) {
        self.task_calls
            .get_or_create(&[("verb", verb), ("answer", answer)])
            .inc();
    }

    pub fn render(&self) -> Result<String, std::fmt::Error> {
        let mut text = String::new();
        encode(&mut text, &self.registry)?;
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_have_the_adapter_prefix() {
        let metrics = Metrics::new();
        metrics.task_call("start", "limit");
        metrics.signals_dropped(3);
        let text = metrics.render().expect("text");
        assert!(text.contains("t3_adapter_task_calls_total{verb=\"start\",answer=\"limit\"} 1"));
        assert!(text.contains("t3_adapter_signals_total{fate=\"dropped\"} 3"));
    }
}
