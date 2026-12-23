mod gateway;
mod ha;
mod queue;
mod results;
mod router;

use std::sync::Arc;

pub use gateway::{Gateway, GatewayError, RESULT_PATH, UTTERANCE_PATH};
pub use ha::{Call, HaAccess, HaAnnouncer, ProfileReader};
pub use queue::{
    AnnouncementHandler, AnnouncementQueue, BUSY_GRACE, Enqueued, LEASE_SECONDS, Producer,
    STALE_AFTER, SchedulerAccess, SchedulerQueue, Station, lease_request,
};
pub use results::{
    PendingResultHandler, RESUME_AFTER, Results, ResultsOptions, result_lease_request,
};
pub use router::{VoiceRouter, profile_or_unknown};

pub type TokenProvider = Arc<dyn Fn() -> String + Send + Sync>;
