use agent_work::{WorkAnswer, WorkCall, WorkError, perform};
use axum::extract::State;

use super::Shared;
use crate::agents::HUB_NOT_READY;

pub async fn call(
    State(state): State<Shared>,
    axum::Json(call): axum::Json<WorkCall>,
) -> axum::Json<WorkAnswer> {
    let answer = match state.host.agents.get() {
        Some(agents) => perform(agents.as_ref(), call).await,
        None => WorkAnswer::Refused(WorkError::new("not_enrolled", HUB_NOT_READY)),
    };
    axum::Json(answer)
}
