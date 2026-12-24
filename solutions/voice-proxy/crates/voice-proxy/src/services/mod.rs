mod gateway;
mod ha;
mod queue;
mod repair;
mod results;
mod router;

use std::sync::Arc;

pub use gateway::{Gateway, GatewayError, RESULT_PATH, UTTERANCE_PATH};
pub use ha::{Call, HaAccess, HaAnnouncer, HaCommandAgent, ProfileReader};
pub use queue::{
    AnnouncementHandler, AnnouncementQueue, BUSY_GRACE, Enqueued, LEASE_SECONDS, Producer,
    STALE_AFTER, SchedulerAccess, SchedulerQueue, Station, lease_request,
};
pub use repair::{Answer, CommandAgent, CommandRepair, Conversed, Repaired};
pub use results::{
    PendingResultHandler, RESUME_AFTER, Results, ResultsOptions, result_lease_request,
};
pub use router::{VoiceRouter, profile_or_unknown};

#[cfg(test)]
pub use repair::testing;

pub type TokenProvider = Arc<dyn Fn() -> String + Send + Sync>;
