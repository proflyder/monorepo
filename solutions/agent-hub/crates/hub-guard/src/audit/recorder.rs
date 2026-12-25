use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use hub_policy::AuditEvent;
use hub_protocol::channel::DenyCode;
use hub_protocol::port::Clock;

use super::AuditTrail;
use super::throttle::{Source, Throttle};
use crate::metrics::Metrics;
use crate::unix_ms;

pub struct Recorder {
    trail: Arc<dyn AuditTrail>,
    latest_unix_ms: AtomicI64,
    throttle: Throttle,
    clock: Arc<dyn Clock>,
    metrics: Arc<Metrics>,
}

impl Recorder {
    #[must_use]
    pub fn new(trail: Arc<dyn AuditTrail>, clock: Arc<dyn Clock>, metrics: Arc<Metrics>) -> Self {
        let latest = trail
            .page(None, 1)
            .ok()
            .and_then(|page| page.first().map(|(_, event)| event.at_unix_ms));
        Self {
            latest_unix_ms: AtomicI64::new(latest.unwrap_or_default()),
            trail,
            throttle: Throttle::default(),
            clock,
            metrics,
        }
    }

    #[must_use]
    pub fn trail(&self) -> &dyn AuditTrail {
        &*self.trail
    }

    #[must_use]
    pub fn latest_unix_ms(&self) -> i64 {
        self.latest_unix_ms.load(Ordering::Relaxed)
    }

    pub fn require(&self, event: AuditEvent) -> Result<(), DenyCode> {
        self.metrics.decision(event.action, event.outcome);
        self.write(event)
    }

    pub fn note(&self, event: AuditEvent) {
        let _ = self.require(event);
    }

    pub fn change(&self, source: Source, event: AuditEvent) {
        self.throttle.begin(source, &event, self.clock.boot_time());
        self.note(event);
    }

    pub fn repeatable(&self, source: &Source, event: AuditEvent) -> Result<(), DenyCode> {
        self.metrics.decision(event.action, event.outcome);
        if self.throttle.admit(source, &event, self.clock.boot_time()) {
            self.write(event)
        } else if self.trail.is_writable() {
            Ok(())
        } else {
            Err(DenyCode::DENY_CODE_AUDIT_UNAVAILABLE)
        }
    }

    pub fn limited(&self, source: &Source, event: AuditEvent) -> Result<(), DenyCode> {
        if self.throttle.allow(source, self.clock.boot_time()) {
            self.require(event)
        } else {
            Err(DenyCode::DENY_CODE_RATE_LIMITED)
        }
    }

    pub fn refusal(&self, source: &Source, event: AuditEvent) {
        let _ = self.repeatable(source, event);
    }

    pub fn flush(&self) {
        for event in self.throttle.take_ended(self.clock.boot_time()) {
            let _ = self.write(event);
        }
    }

    fn write(&self, event: AuditEvent) -> Result<(), DenyCode> {
        let at = unix_ms(event.at);
        self.trail.record(event).map_err(|_| {
            self.metrics.audit_failure();
            DenyCode::DENY_CODE_AUDIT_UNAVAILABLE
        })?;
        self.latest_unix_ms.store(at, Ordering::Relaxed);
        Ok(())
    }
}
