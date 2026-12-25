mod chain;
mod log;
mod recorder;
mod throttle;

pub use chain::{ChainError, Head, StoredEvent};
pub use log::{FileAudit, LogError, verify_directory};
pub use recorder::Recorder;

use hub_policy::{AuditSink, AuditUnavailable};

pub trait AuditTrail: AuditSink {
    fn page(
        &self,
        before: Option<u64>,
        size: usize,
    ) -> Result<Vec<(u64, StoredEvent)>, AuditUnavailable>;

    fn is_writable(&self) -> bool;
}
