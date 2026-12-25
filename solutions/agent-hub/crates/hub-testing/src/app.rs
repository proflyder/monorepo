use std::collections::HashMap;
use std::sync::Mutex;

use hub_guard::{AppDialer, DialError};
use hub_protocol::key::AppId;
use tokio::io::{DuplexStream, duplex};
use tokio::sync::mpsc;

use crate::{DUPLEX_BYTES, lock};

#[derive(Debug, Default)]
pub struct MemoryApps(Mutex<HashMap<AppId, mpsc::UnboundedSender<DuplexStream>>>);

impl MemoryApps {
    pub fn start(&self, app: AppId) -> mpsc::UnboundedReceiver<DuplexStream> {
        let (sender, receiver) = mpsc::unbounded_channel();
        lock(&self.0).insert(app, sender);
        receiver
    }
}

impl AppDialer for MemoryApps {
    type Stream = DuplexStream;

    async fn dial(&self, app: &AppId) -> Result<DuplexStream, DialError> {
        let connections = lock(&self.0).get(app).cloned().ok_or(DialError::Unknown)?;
        let (guard, server) = duplex(DUPLEX_BYTES);
        connections
            .send(server)
            .map_err(|_| DialError::Unavailable)?;
        Ok(guard)
    }
}
