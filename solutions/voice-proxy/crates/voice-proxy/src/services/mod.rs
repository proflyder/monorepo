mod gateway;
mod ha;
mod queue;
mod results;
mod router;

use std::sync::Arc;

pub use gateway::{Gateway, GatewayError, RESULT_PATH, UTTERANCE_PATH};
pub use ha::{Call, HaAccess, HaAnnouncer, ProfileReader};
pub use queue::{
    AnnouncementHandler, BUSY_GRACE, LEASE_SECONDS, Producer, STALE_AFTER, SchedulerAccess,
    SchedulerQueue, Station, StationGate, lease_request, station_idle,
};
pub use results::{Results, ResultsOptions};
pub use router::{VoiceRouter, profile_or_unknown};

pub type TokenProvider = Arc<dyn Fn() -> String + Send + Sync>;
