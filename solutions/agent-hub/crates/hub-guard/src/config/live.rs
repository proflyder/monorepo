use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use hub_policy::rules::Rules;
use hub_policy::{Policy, PolicyQuery};
use hub_protocol::channel::{DenyCode, Role};
use hub_protocol::key::AppId;

use super::NodeConfig;

#[derive(Debug)]
struct Current {
    config: Arc<NodeConfig>,
    valid: bool,
}

#[derive(Debug)]
pub struct LiveConfig(RwLock<Current>);

impl LiveConfig {
    #[must_use]
    pub fn new(config: NodeConfig) -> Self {
        Self(RwLock::new(Current {
            config: Arc::new(config),
            valid: true,
        }))
    }

    #[must_use]
    pub fn current(&self) -> Arc<NodeConfig> {
        self.read(|current| current.config.clone())
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.read(|current| current.valid)
    }

    pub fn replace(&self, config: NodeConfig) -> bool {
        let mut current = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let changed = !current.valid || *current.config != config;
        if changed {
            *current = Current {
                config: Arc::new(config),
                valid: true,
            };
        }
        drop(current);
        changed
    }

    pub fn invalidate(&self) -> bool {
        let mut current = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let changed = current.valid;
        if changed {
            let without_apps = NodeConfig {
                apps: BTreeMap::new(),
                rules: Rules::default(),
                ..(*current.config).clone()
            };
            *current = Current {
                config: Arc::new(without_apps),
                valid: false,
            };
        }
        drop(current);
        changed
    }

    fn read<T>(&self, read: impl FnOnce(&Current) -> T) -> T {
        read(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Policy for LiveConfig {
    fn revision(&self) -> u64 {
        self.current().rules.revision()
    }

    fn max_duration(&self, role: Role, app: &AppId) -> Option<Duration> {
        self.current().rules.max_duration(role, app)
    }

    fn check(&self, query: &PolicyQuery) -> Result<(), DenyCode> {
        self.current().rules.check(query)
    }
}
