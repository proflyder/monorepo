use std::collections::BTreeMap;
use std::sync::Mutex;

use hub_protocol::channel::AppState;
use hub_protocol::key::AppId;

use crate::lock;

#[derive(Debug, Default)]
pub struct AppHealth(Mutex<BTreeMap<AppId, bool>>);

impl AppHealth {
    pub fn answered(&self, app: &AppId, answered: bool) {
        lock(&self.0).insert(app.clone(), answered);
    }

    #[must_use]
    pub fn state(&self, app: &AppId) -> AppState {
        match lock(&self.0).get(app) {
            Some(true) => AppState::APP_STATE_RUNNING,
            Some(false) => AppState::APP_STATE_DOWN,
            None => AppState::APP_STATE_UNSPECIFIED,
        }
    }
}
