use std::sync::Arc;
use std::time::Duration;

use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;

use crate::audit::{Action, Auditor, Event};
use crate::device::{DeviceStore, Error};

const POLL: Duration = Duration::from_secs(30);
const PRINCIPAL: &str = "service";

pub async fn announce(device: &DeviceStore, audit: &Auditor) -> Result<(), Error> {
    let Some(revocation) = device.pending_revocation().await? else {
        return Ok(());
    };
    if device.announce(&revocation) {
        audit.record(&Event {
            action: Action::DeviceRevoke,
            principal: PRINCIPAL,
            path: None,
            key: None,
            version: None,
            outcome: "ok",
            detail: Some(revocation.device_id()),
        });
    }
    if let Err(error) = device.clear_revocation(revocation).await {
        tracing::warn!(%error, "revocation marker was not cleared");
    }
    Ok(())
}

pub async fn watch(device: Arc<DeviceStore>, audit: Arc<Auditor>, cancel: CancellationToken) {
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            _ = tick.tick() => {
                if let Err(error) = announce(&device, &audit).await {
                    tracing::debug!(%error, "revocation check failed");
                }
            }
        }
    }
}
