use std::sync::Arc;

use hub_policy::AuditEvent;
use hub_protocol::channel::DenyCode;
use hub_protocol::port::Clock;

use super::AuditTrail;
use super::throttle::Throttle;
use crate::metrics::Metrics;

pub struct Recorder {
    trail: Arc<dyn AuditTrail>,
    throttle: Throttle,
    clock: Arc<dyn Clock>,
    metrics: Arc<Metrics>,
}

impl Recorder {
    #[must_use]
    pub fn new(trail: Arc<dyn AuditTrail>, clock: Arc<dyn Clock>, metrics: Arc<Metrics>) -> Self {
        Self {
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

    pub fn require(&self, event: AuditEvent) -> Result<(), DenyCode> {
        self.metrics.decision(event.action, event.outcome);
        self.write(event)
    }

    pub fn note(&self, event: AuditEvent) {
        let _ = self.require(event);
    }

    pub fn refusal(&self, event: AuditEvent) {
        self.metrics.decision(event.action, event.outcome);
        if self.throttle.admit(&event, self.clock.boot_time()) {
            let _ = self.write(event);
        }
    }

    pub fn flush(&self) {
        for event in self.throttle.take_ended(self.clock.boot_time()) {
            let _ = self.write(event);
        }
    }

    fn write(&self, event: AuditEvent) -> Result<(), DenyCode> {
        self.trail.record(event).map_err(|_| {
            self.metrics.audit_failure();
            DenyCode::DENY_CODE_AUDIT_UNAVAILABLE
        })
    }
}
